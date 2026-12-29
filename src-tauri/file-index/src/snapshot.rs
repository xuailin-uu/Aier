use super::*;
use std::io::{BufRead, BufReader, BufWriter, Read, Write};

const MAGIC: &[u8; 8] = b"TBFIDX06";
const DEFERRED_BYTES: usize = 16 * 1024 * 1024;

fn string(out: &mut impl Write, value: &str) -> io::Result<()> {
    out.write_all(
        &u32::try_from(value.len())
            .map_err(|_| invalid())?
            .to_le_bytes(),
    )?;
    out.write_all(value.as_bytes())
}
fn bytes<const N: usize>(input: &mut impl Read) -> io::Result<[u8; N]> {
    let mut data = [0; N];
    input.read_exact(&mut data)?;
    Ok(data)
}
fn read_string(input: &mut impl Read) -> io::Result<String> {
    let len = u32::from_le_bytes(bytes(input)?) as usize;
    // Windows extended paths are at most 32767 UTF-16 code units.
    if len > 32768 * 4 {
        return Err(invalid());
    }
    let mut buf = vec![0; len];
    input.read_exact(&mut buf)?;
    String::from_utf8(buf).map_err(|_| invalid())
}
fn check_cache(path: &Path) -> io::Result<()> {
    let folder = fs::symlink_metadata(path.parent().ok_or_else(invalid)?)?;
    if !folder.is_dir() || is_link(&folder) {
        return Err(invalid());
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() || is_link(&meta) => Err(invalid()),
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

impl Index {
    /// Publish only a sealed frame. An interrupted write leaves the last
    /// committed generation intact, including when replacing a Windows file.
    pub fn save(&self, path: &Path, identity: &str, stop: &dyn Fn() -> bool) -> io::Result<()> {
        self.save_with_progress(path, identity, stop, &|_| {})
    }

    pub fn save_with_progress(
        &self,
        path: &Path,
        identity: &str,
        stop: &dyn Fn() -> bool,
        progress: &dyn Fn(u64),
    ) -> io::Result<()> {
        self.write_snapshot(path, identity, false, stop, progress)
    }

    /// A partial walk cannot claim to cover the volume up to a USN cursor.
    pub fn save_progress(
        &self,
        path: &Path,
        identity: &str,
        stop: &dyn Fn() -> bool,
    ) -> io::Result<()> {
        self.write_snapshot(path, identity, true, stop, &|_| {})
    }

    fn write_snapshot(
        &self,
        path: &Path,
        identity: &str,
        partial: bool,
        stop: &dyn Fn() -> bool,
        progress: &dyn Fn(u64),
    ) -> io::Result<()> {
        let parent = path.parent().ok_or_else(invalid)?;
        fs::create_dir_all(parent)?;
        check_cache(path)?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        let mut encoder = zstd::Encoder::new(&mut temp, 3)?;
        encoder.include_checksum(true)?;
        let mut out = BufWriter::new(encoder);
        out.write_all(MAGIC)?;
        string(&mut out, identity)?;
        let (journal, usn) = self.checkpoint.unwrap_or((0, -1));
        out.write_all(&[u8::from(partial)])?;
        out.write_all(&journal.to_le_bytes())?;
        out.write_all(&usn.to_le_bytes())?;
        out.write_all(&(self.folders.len() as u64).to_le_bytes())?;
        for (position, (key, entry)) in self.folders.iter().enumerate() {
            let rows = &entry.rows;
            out.write_all(&entry.stamp.to_le_bytes())?;
            if stop() {
                return Err(cancelled());
            }
            let folder = self.folder_path(key);
            let rel = folder.strip_prefix(&self.root).map_err(|_| invalid())?;
            string(&mut out, rel.to_str().ok_or_else(invalid)?)?;
            out.write_all(&(rows.len() as u64).to_le_bytes())?;
            for (i, row) in rows.iter().enumerate() {
                if i % 2048 == 0 && stop() {
                    return Err(cancelled());
                }
                string(&mut out, self.names.raw(row.name()))?;
                out.write_all(&[row.directory() as u8])?;
            }
            if (position + 1) % 4096 == 0 || position + 1 == self.folders.len() {
                progress((position + 1) as u64);
            }
        }
        out.write_all(&(self.missed.len() as u64).to_le_bytes())?;
        for dir in &self.missed {
            if stop() {
                return Err(cancelled());
            }
            let rel = dir.strip_prefix(&self.root).map_err(|_| invalid())?;
            string(&mut out, rel.to_str().ok_or_else(invalid)?)?;
        }
        out.write_all(&(self.deferred.len() as u64).to_le_bytes())?;
        for id in &self.deferred {
            out.write_all(&id.to_le_bytes())?;
        }
        out.into_inner()?.finish()?;
        temp.as_file().sync_all()?;
        if stop() {
            return Err(cancelled());
        }
        temp.persist(path).map_err(|e| e.error)?;
        Ok(())
    }

    pub fn load(
        mut self,
        path: &Path,
        identity: &str,
        stop: &dyn Fn() -> bool,
    ) -> io::Result<Self> {
        check_cache(path)?;
        let mut decoder = zstd::Decoder::new(fs::File::open(path)?)?.single_frame();
        decoder.window_log_max(24)?;
        let mut input = BufReader::new(decoder);
        let magic = bytes::<8>(&mut input)?;
        let legacy = &magic == b"TBFIDX02";
        let deferred = &magic == b"TBFIDX05" || &magic == MAGIC;
        let stamped = &magic == b"TBFIDX04" || deferred;
        if (!legacy && &magic != b"TBFIDX03" && !stamped) || read_string(&mut input)? != identity {
            return Err(invalid());
        }
        let partial = if &magic == MAGIC {
            match bytes(&mut input)? {
                [0] => false,
                [1] => true,
                _ => return Err(invalid()),
            }
        } else {
            false
        };
        let journal = u64::from_le_bytes(bytes(&mut input)?);
        let usn = i64::from_le_bytes(bytes(&mut input)?);
        let cursor = (usn >= 0).then_some((journal, usn));
        if partial {
            self.resume_from = cursor;
        } else {
            self.checkpoint = cursor;
        }
        let dirs = u64::from_le_bytes(bytes(&mut input)?);
        for _ in 0..dirs {
            if stop() {
                return Err(cancelled());
            }
            let stamp = if stamped {
                u64::from_le_bytes(bytes(&mut input)?)
            } else {
                0
            };
            let rel = read_string(&mut input)?;
            if !Path::new(&rel)
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
            {
                return Err(invalid());
            }
            let dir = if rel.is_empty() {
                self.root.clone()
            } else {
                self.root.join(rel)
            };
            if !self.allowed(&dir) || self.folder(&dir).is_some() {
                return Err(invalid());
            }
            let count = u64::from_le_bytes(bytes(&mut input)?);
            if count > (self.budget / ROW_BYTES) as u64 {
                return Err(invalid());
            }
            let mut rows = Vec::new();
            for i in 0..count {
                if i % 2048 == 0 && stop() {
                    return Err(cancelled());
                }
                let name = self.intern(&read_string(&mut input)?)?;
                let directory = match bytes(&mut input)? {
                    [1] => true,
                    [0] => false,
                    _ => return Err(invalid()),
                };
                if legacy {
                    let _metadata = bytes::<16>(&mut input)?;
                }
                rows.push(Row::new(name, directory));
            }
            self.replace(dir, rows, stamp)?;
        }
        if stamped {
            let skipped = u64::from_le_bytes(bytes(&mut input)?);
            for _ in 0..skipped {
                if stop() {
                    return Err(cancelled());
                }
                let rel = read_string(&mut input)?;
                if !Path::new(&rel)
                    .components()
                    .all(|c| matches!(c, Component::Normal(_)))
                {
                    return Err(invalid());
                }
                let path = self.root.join(rel);
                if !self.allowed(&path) || self.missed.contains(&path) {
                    return Err(invalid());
                }
                self.mark_missed(&path)?;
            }
        }
        if deferred {
            let n = u64::from_le_bytes(bytes(&mut input)?);
            if n > (DEFERRED_BYTES / size_of::<u64>()) as u64 {
                return Err(invalid());
            }
            let mut ids = Vec::with_capacity(n as usize);
            for _ in 0..n {
                if stop() {
                    return Err(cancelled());
                }
                ids.push(u64::from_le_bytes(bytes(&mut input)?));
            }
            self.set_deferred(ids)?;
        }
        if input.read(&mut [0])? != 0 || self.folder(&self.root).is_none() {
            return Err(invalid());
        }
        let mut tail = input.into_inner().finish();
        while !tail.fill_buf()?.is_empty() {
            if stop() {
                return Err(cancelled());
            }
            match read_batch(&mut tail) {
                Ok(raw) => self.apply_batch(&raw, stop)?,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::UnexpectedEof | io::ErrorKind::InvalidData
                    ) =>
                {
                    // Never append behind a torn frame. The next flush
                    // atomically compacts the verified prefix instead.
                    self.torn_tail = true;
                    break;
                }
                Err(e) => return Err(e),
            }
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_preserves_cursor_and_rejects_substitution() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        fs::write(root.join("demo.txt"), b"demo").unwrap();
        let cache = root.join(".cache");
        let path = cache.join("index");
        let fresh = || Index::new(root.into(), cache.clone(), 1024 * 1024);
        let mut index = fresh();
        index.refresh(root, &|| false).unwrap();
        index.checkpoint = Some((77, 879));
        index.set_deferred(vec![30, 29, 30]).unwrap();
        index.save(&path, "serial", &|| false).unwrap();
        let restored = fresh().load(&path, "serial", &|| false).unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored.checkpoint, index.checkpoint);
        assert_eq!(&*restored.deferred, &[29, 30]);
        assert!(fresh().load(&path, "other", &|| false).is_err());
        assert!(index.save(&cache, "serial", &|| false).is_err());
        #[cfg(unix)]
        {
            let link = root.join("link");
            std::os::unix::fs::symlink(&cache, &link).unwrap();
            assert!(
                index
                    .save(&link.join("index"), "serial", &|| false)
                    .is_err()
            );
            assert!(
                fresh()
                    .load(&link.join("index"), "serial", &|| false)
                    .is_err()
            );
        }
    }
}

#[cfg(test)]
#[test]
fn legacy_metadata_is_skipped_and_visible_hits_use_checked_live_metadata() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let cache = root.join(".cache");
    fs::create_dir(&cache).unwrap();
    let path = cache.join("index");
    let mut old = zstd::Encoder::new(fs::File::create(&path).unwrap(), 1).unwrap();
    old.write_all(b"TBFIDX02").unwrap();
    string(&mut old, "serial").unwrap();
    old.write_all(&77u64.to_le_bytes()).unwrap();
    old.write_all(&123i64.to_le_bytes()).unwrap();
    old.write_all(&1u64.to_le_bytes()).unwrap();
    string(&mut old, "").unwrap();
    old.write_all(&2u64.to_le_bytes()).unwrap();
    for raw in ["a.txt", "b.txt"] {
        string(&mut old, raw).unwrap();
        old.write_all(&[0]).unwrap();
        old.write_all(&42u64.to_le_bytes()).unwrap();
        old.write_all(&12i64.to_le_bytes()).unwrap();
    }
    old.finish().unwrap();
    fs::write(root.join("b.txt"), "current").unwrap();
    let fresh = || Index::new(root.into(), cache.clone(), 1024 * 1024);
    let old = fresh().load(&path, "serial", &|| false).unwrap();
    old.save(&path, "serial", &|| false).unwrap();
    let restored = fresh().load(&path, "serial", &|| false).unwrap();
    for index in [&old, &restored] {
        assert_eq!(index.checkpoint, Some((77, 123)));
        let mut page = Page::default();
        Query::parse("ext:txt", false, false, None)
            .unwrap()
            .append(index, 0, 2, &mut page, &|| false)
            .unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(page.hits[0].size, u64::MAX);
        assert_eq!(page.hits[0].modified_ms, -1);
        assert_eq!(page.hits[1].size, 7);
        assert!(page.hits[1].modified_ms > 12);
    }
}

#[cfg(test)]
#[test]
fn interrupted_scan_resumes_unchanged_rows_and_reconciles_nested_changes() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let cache = root.join(".cache");
    let path = cache.join("resume.idx");
    let fresh = || Index::new(root.to_owned(), cache.clone(), 1024 * 1024);
    for folder in ["a/inner", "b", "c"] {
        fs::create_dir_all(root.join(folder)).unwrap();
        fs::write(root.join(folder).join("old.txt"), "").unwrap();
    }
    let mut index = fresh();
    let mut walk = Walk::new(root.into());
    for _ in 0..3 {
        assert!(walk.step(&mut index, &|| false).unwrap());
    }
    assert_eq!(index.directory_count(), 3);
    index.checkpoint = Some((123, 456));
    index.save_progress(&path, "vol", &|| false).unwrap();
    assert!(index.save(&path, "vol", &|| true).is_err());
    let mut restored = fresh().load(&path, "vol", &|| false).unwrap();
    assert_eq!(restored.checkpoint, None);
    assert_eq!(restored.resume_from, Some((123, 456)));
    assert_eq!(restored.directory_count(), 3);
    let mut resume = Walk::reconcile(root.into());
    while resume.step(&mut restored, &|| false).unwrap() {}
    assert_eq!(restored.directory_count(), 5);
    assert_eq!(restored.len(), 7);
    restored.save(&path, "vol", &|| false).unwrap();

    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::rename(root.join("a/inner/old.txt"), root.join("a/inner/new.txt")).unwrap();
    fs::remove_dir_all(root.join("b")).unwrap();
    fs::create_dir_all(root.join("d/sub")).unwrap();
    fs::write(root.join("d/sub/add.txt"), "").unwrap();
    let mut restored = fresh().load(&path, "vol", &|| false).unwrap();
    let mut resume = Walk::reconcile(root.into());
    while resume.step(&mut restored, &|| false).unwrap() {}
    assert_eq!(restored.directory_count(), 6);
    assert_eq!(restored.len(), 8);
    assert!(restored.folder(&root.join("b")).is_none());
    let mut page = Page::default();
    Query::parse("new.txt", false, false, None)
        .unwrap()
        .append(&restored, 0, 10, &mut page, &|| false)
        .unwrap();
    assert_eq!(page.total, 1);
    let revision = restored.revision();
    let mut resume = Walk::reconcile(root.into());
    while resume.step(&mut restored, &|| false).unwrap() {}
    assert_eq!(restored.revision(), revision);
}

#[cfg(test)]
#[test]
fn skipped_folders_round_trip_with_cursor_and_recover_after_access_returns() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let cache = root.join(".cache");
    let path = cache.join("index");
    let fresh = || Index::new(root.into(), cache.clone(), 1024 * 1024);
    let child = root.join("protected");
    fs::create_dir(&child).unwrap();
    fs::write(child.join("ok.txt"), "").unwrap();
    let mut index = fresh();
    index.refresh(root, &|| false).unwrap();
    index.mark_missed(&child).unwrap();
    index.checkpoint = Some((17, 80));
    index.save(&path, "vol", &|| false).unwrap();
    let mut restored = fresh().load(&path, "vol", &|| false).unwrap();
    assert_eq!(restored.checkpoint, index.checkpoint);
    assert_eq!(restored.missed_paths().next(), Some(&child));
    assert_eq!(restored.estimated_bytes(), index.estimated_bytes());
    let mut walk = Walk::reconcile(root.into());
    while walk.step(&mut restored, &|| false).unwrap() {}
    assert_eq!(restored.missed(), 0);
    assert_eq!(restored.len(), 2);
}

// One self-contained, checksummed directory batch per scheduling slice.
// Larger listings are checkpointed through the streaming snapshot writer.
const BATCH_BYTES: usize = 2 * 1024 * 1024;
const TAG: &[u8; 4] = b"DIR1";

#[derive(Default)]
pub struct SaveBatch {
    raw: Vec<u8>,
    base: bool,
    rewrite: bool,
    appended: u64,
}
impl SaveBatch {
    pub fn loaded(index: &Index) -> Self {
        Self {
            base: !index.torn_tail,
            ..Self::default()
        }
    }

    pub(super) fn record(&mut self, index: &Index, path: &Path) {
        if self.rewrite {
            return;
        }
        if !self.base || self.encode(index, path).is_err() {
            self.raw.clear();
            self.rewrite = true;
        }
    }

    fn encode(&mut self, index: &Index, path: &Path) -> io::Result<()> {
        let relative = path
            .strip_prefix(&index.root)
            .map_err(|_| invalid())?
            .to_str()
            .ok_or_else(invalid)?;
        if self.raw.len() + relative.len() + 22 > BATCH_BYTES {
            return Err(invalid());
        }
        string(&mut self.raw, relative)?;
        self.raw.push(u8::from(index.missed.contains(path)));
        let entry = index
            .key(path)
            .and_then(|k| index.folders.get(k.as_slice()));
        let Some(entry) = entry else {
            self.raw.push(0);
            return Ok(());
        };
        self.raw.push(1);
        self.raw.extend_from_slice(&entry.stamp.to_le_bytes());
        self.raw
            .extend_from_slice(&(entry.rows.len() as u64).to_le_bytes());
        for row in &entry.rows {
            let name = index.names.raw(row.name());
            if self.raw.len() + name.len() + 5 > BATCH_BYTES {
                return Err(invalid());
            }
            string(&mut self.raw, name)?;
            self.raw.push(u8::from(row.directory()));
        }
        Ok(())
    }

    pub fn needs_snapshot(&self) -> bool {
        self.rewrite
    }
    pub fn pending(&self) -> bool {
        self.rewrite || !self.raw.is_empty()
    }
    pub fn full(&self) -> bool {
        self.raw.len() >= BATCH_BYTES / 2
    }
    pub fn compact_due(&self) -> bool {
        self.appended >= 32 * 1024 * 1024
    }
    pub fn committed(&mut self) {
        *self = Self {
            base: true,
            ..Self::default()
        };
    }

    pub fn flush(
        &mut self,
        index: &Index,
        path: &Path,
        identity: &str,
        stop: &dyn Fn() -> bool,
    ) -> io::Result<()> {
        if !self.pending() {
            return Ok(());
        }
        let result = if self.rewrite {
            index.save_progress(path, identity, stop).map(|_| 0)
        } else {
            self.append(path)
        };
        self.raw.clear();
        match result {
            Ok(bytes) => {
                if self.rewrite {
                    self.appended = 0
                }
                self.appended += bytes;
                self.base = true;
                self.rewrite = false;
                Ok(())
            }
            Err(e) => {
                self.rewrite = true;
                Err(e)
            }
        }
    }

    fn append(&self, path: &Path) -> io::Result<u64> {
        check_cache(path)?;
        let mut encoder = zstd::Encoder::new(Vec::new(), 1)?;
        encoder.include_checksum(true)?;
        encoder.write_all(&self.raw)?;
        let bytes = encoder.finish()?;
        let mut file = fs::OpenOptions::new().append(true).open(path)?;
        file.write_all(TAG)?;
        file.write_all(&(bytes.len() as u32).to_le_bytes())?;
        file.write_all(&bytes)?;
        file.sync_data()?;
        Ok((bytes.len() + 8) as u64)
    }
}
fn read_batch(input: &mut impl Read) -> io::Result<Vec<u8>> {
    if &bytes::<4>(input)? != TAG {
        return Err(invalid());
    }
    let len = u32::from_le_bytes(bytes(input)?) as usize;
    if len == 0 || len > BATCH_BYTES * 2 {
        return Err(invalid());
    }
    let mut frame = vec![0; len];
    input.read_exact(&mut frame)?;
    let mut decoder = zstd::Decoder::new(frame.as_slice())?;
    decoder.window_log_max(23)?;
    let mut raw = Vec::new();
    decoder
        .take(BATCH_BYTES as u64 + 1)
        .read_to_end(&mut raw)
        .map_err(|_| invalid())?;
    if raw.len() > BATCH_BYTES || raw.is_empty() {
        return Err(invalid());
    }
    Ok(raw)
}

impl Index {
    fn apply_batch(&mut self, mut data: &[u8], stop: &dyn Fn() -> bool) -> io::Result<()> {
        while !data.is_empty() {
            if stop() {
                return Err(cancelled());
            }
            let rel = read_string(&mut data)?;
            if !Path::new(&rel)
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
            {
                return Err(invalid());
            }
            let path = if rel.is_empty() {
                self.root.clone()
            } else {
                self.root.join(rel)
            };
            if !self.allowed(&path) {
                return Err(invalid());
            }
            let missing = match bytes(&mut data)? {
                [0] => false,
                [1] => true,
                _ => return Err(invalid()),
            };
            match bytes(&mut data)? {
                [0] if path != self.root => {
                    self.forget(&path);
                    if missing {
                        self.mark_missed(&path)?;
                    }
                }
                [1] => {
                    let stamp = u64::from_le_bytes(bytes(&mut data)?);
                    let count = u64::from_le_bytes(bytes(&mut data)?);
                    if count > (data.len() / 5) as u64 {
                        return Err(invalid());
                    }
                    let mut rows = Vec::with_capacity(count as usize);
                    for _ in 0..count {
                        let name = self.intern(&read_string(&mut data)?)?;
                        let dir = match bytes(&mut data)? {
                            [0] => false,
                            [1] => true,
                            _ => return Err(invalid()),
                        };
                        rows.push(Row::new(name, dir));
                    }
                    self.commit_listing(&path, rows, stamp, missing)?;
                }
                _ => return Err(invalid()),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn durable_directory_batches_resume_and_ignore_only_a_torn_tail() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cache = root.join("cache");
    let path = cache.join("drive.idx");
    let fresh = || Index::new(root.into(), cache.clone(), 2 << 20);
    for name in ["a", "b", "c"] {
        fs::create_dir(root.join(name)).unwrap();
        fs::write(root.join(name).join("visible.txt"), "").unwrap();
    }
    let mut index = fresh();
    index.checkpoint = Some((30, 100));
    let mut batch = SaveBatch::default();
    let mut walk = Walk::new(root.into());
    let mut offsets = Vec::new();
    for _ in 0..3 {
        assert!(
            walk.step_recorded(&mut index, &mut batch, &|| false)
                .unwrap()
        );
        batch.flush(&index, &path, "vol", &|| false).unwrap();
        offsets.push(fs::metadata(&path).unwrap().len());
        let loaded = fresh().load(&path, "vol", &|| false).unwrap();
        assert_eq!(index.len(), loaded.len());
        assert_eq!(loaded.resume_from, Some((30, 100)));
    }
    assert!(offsets.windows(2).all(|pair| pair[0] < pair[1]));
    let whole = fs::read(&path).unwrap();
    for n in [offsets[1] + 1, offsets[1] + 6, offsets[2] - 1] {
        fs::write(&path, &whole[..n as usize]).unwrap();
        let restored = fresh().load(&path, "vol", &|| false).unwrap();
        assert!(restored.torn_tail);
        assert_eq!(restored.directory_count(), 2);
    }
    let mut restored = fresh().load(&path, "vol", &|| false).unwrap();
    let mut pending = SaveBatch::loaded(&restored);
    let mut walk = Walk::resume(root.into());
    let generation = restored.revision();
    while walk
        .step_recorded(&mut restored, &mut pending, &|| false)
        .unwrap()
    {}
    assert_eq!(restored.revision() - generation, 2);
    assert_eq!(restored.len(), 6);
    assert!(pending.needs_snapshot());
    pending.flush(&restored, &path, "vol", &|| false).unwrap();
    assert_eq!(fresh().load(&path, "vol", &|| false).unwrap().len(), 6);
    // An ordinary live rename must also survive without a full snapshot.
    restored.save(&path, "vol", &|| false).unwrap();
    pending.committed();
    fs::rename(root.join("a"), root.join("new")).unwrap();
    let mut walk = Walk::new(root.into());
    while walk
        .step_recorded(&mut restored, &mut pending, &|| false)
        .unwrap()
    {}
    pending.flush(&restored, &path, "vol", &|| false).unwrap();
    let loaded = fresh().load(&path, "vol", &|| false).unwrap();
    assert!(loaded.folder(&root.join("a")).is_none());
    assert_eq!(loaded.folder(&root.join("new")).unwrap().len(), 1);
    assert_eq!(loaded.len(), 6);
}
