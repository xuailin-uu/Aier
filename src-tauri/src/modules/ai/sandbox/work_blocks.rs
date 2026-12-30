use super::*;

const BLOCK: usize = 192 * 1024;
const INLINE: usize = 4096;

#[derive(Serialize, Deserialize)]
pub(super) struct WorkFile {
    sha256: String,
    bytes: usize,
    blocks: Vec<String>,
}
pub(super) type Index = BTreeMap<String, WorkFile>;

fn error() -> AppErrorDto {
    AppErrorDto::new(
        "ai.agent_work_data_invalid",
        "临时文件无法按原有摘要完整恢复，未重新执行命令",
    )
}

fn eligible(path: &str) -> bool {
    path.starts_with("/work/") && !path.starts_with("/work/current-") && !image_path(path)
}

fn prepare(mut record: Record) -> AppResult<(Record, String, Files)> {
    let mut chunks = Files::new();
    let mut plain = BTreeMap::new();
    let mut inline = BTreeMap::new();
    for (path, value) in std::mem::take(&mut record.delta) {
        if let Some(data) = value
            .as_ref()
            .filter(|s| s.len() >= INLINE && eligible(&path))
        {
            let bytes = decode(data)?;
            let mut file = WorkFile {
                sha256: digest(&bytes),
                bytes: bytes.len(),
                blocks: Vec::new(),
            };
            for block in bytes.chunks(BLOCK) {
                let compressed = zstd::bulk::compress(block, 1).map_err(|_| error())?;
                let id = digest(&compressed);
                chunks
                    .entry(id.clone())
                    .or_insert_with(|| STANDARD.encode(compressed));
                file.blocks.push(id);
            }
            record.work_blocks.insert(path.clone(), file);
            plain.insert(path, value);
        } else {
            inline.insert(path, value);
        }
    }
    record.delta = inline;
    let stored = serde_json::to_string(&record).map_err(|_| invalid())?;
    record.delta.append(&mut plain);
    record.work_blocks.clear();
    Ok((record, stored, chunks))
}

pub(super) async fn finish(scope: &Scope<'_>, id: &str, record: Record) -> AppResult<Record> {
    if !record
        .delta
        .iter()
        .any(|(path, data)| eligible(path) && data.as_ref().is_some_and(|s| s.len() >= INLINE))
    {
        scope
            .store
            .finish_operation(
                id,
                &serde_json::to_string(&record).map_err(|_| invalid())?,
                false,
            )
            .await?;
        return Ok(record);
    }
    let (record, stored, chunks) =
        projects::blocking(scope.slots.clone(), move || prepare(record)).await?;
    scope
        .store
        .finish_with_chunks(id, &stored, false, chunks)
        .await?;
    Ok(record)
}

fn keys(index: &Index) -> Vec<&str> {
    index
        .values()
        .flat_map(|f| f.blocks.iter().map(String::as_str))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn unpack(index: Index, chunks: Files) -> AppResult<Files> {
    let mut files = Files::new();
    for (path, file) in index {
        path_scope(&path)?;
        if !eligible(&path)
            || file.blocks.is_empty()
            || file.blocks.len() != file.bytes.div_ceil(BLOCK)
        {
            return Err(error());
        }
        let mut hash = Sha256::new();
        let mut encoded = String::new();
        let mut remaining = file.bytes;
        for id in file.blocks {
            let compressed = decode(chunks.get(&id).ok_or_else(error)?)?;
            if digest(&compressed) != id {
                return Err(error());
            }
            let size = remaining.min(BLOCK);
            let block = zstd::bulk::decompress(&compressed, size).map_err(|_| error())?;
            if block.len() != size {
                return Err(error());
            }
            hash.update(&block);
            STANDARD.encode_string(&block, &mut encoded);
            remaining -= size;
        }
        if remaining != 0 || format!("{:x}", hash.finalize()) != file.sha256 {
            return Err(error());
        }
        files.insert(path, encoded);
    }
    Ok(files)
}

impl Sandbox {
    pub(super) async fn restore_work(
        &mut self,
        store: &AgentJournal,
        slots: Arc<Semaphore>,
    ) -> AppResult<()> {
        if !self.pending_work.is_empty() {
            let chunks = store.work_chunks(&keys(&self.pending_work)).await?;
            let index = std::mem::take(&mut self.pending_work);
            self.files
                .extend(projects::blocking(slots, move || unpack(index, chunks)).await?);
        }
        Ok(())
    }

    pub(super) async fn restore_diff_work(
        &mut self,
        pool: &sqlx::SqlitePool,
        thread: &str,
        message: &str,
    ) -> AppResult<()> {
        if !self.pending_work.is_empty() {
            let chunks =
                AgentJournal::diff_chunks(pool, thread, message, &keys(&self.pending_work)).await?;
            self.files
                .extend(unpack(std::mem::take(&mut self.pending_work), chunks)?);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
