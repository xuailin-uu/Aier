use super::*;
use std::io::{BufReader, BufWriter, Read, Write};

const MAGIC: &[u8; 8] = b"TBFIDX03";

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
        let parent = path.parent().ok_or_else(invalid)?;
        fs::create_dir_all(parent)?;
        check_cache(path)?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        let mut encoder = zstd::Encoder::new(&mut temp, 3)?;
        encoder.include_checksum(true)?;
        let mut out = BufWriter::new(encoder);
        out.write_all(MAGIC)?;
        string(&mut out, identity)?;
        let (journal, usn) = self
            .checkpoint
            .filter(|_| self.missed.is_empty())
            .unwrap_or((0, -1));
        out.write_all(&journal.to_le_bytes())?;
        out.write_all(&usn.to_le_bytes())?;
        out.write_all(&(self.folders.len() as u64).to_le_bytes())?;
        for (key, rows) in &self.folders {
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
                string(&mut out, &self.names[row.name() as usize].raw)?;
                out.write_all(&[row.directory() as u8])?;
            }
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
        let mut decoder = zstd::Decoder::new(fs::File::open(path)?)?;
        decoder.window_log_max(24)?;
        let mut input = BufReader::new(decoder);
        let magic = bytes::<8>(&mut input)?;
        let legacy = &magic == b"TBFIDX02";
        if (!legacy && &magic != MAGIC) || read_string(&mut input)? != identity {
            return Err(invalid());
        }
        let journal = u64::from_le_bytes(bytes(&mut input)?);
        let usn = i64::from_le_bytes(bytes(&mut input)?);
        self.checkpoint = (usn >= 0).then_some((journal, usn));
        let dirs = u64::from_le_bytes(bytes(&mut input)?);
        for _ in 0..dirs {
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
            self.replace(dir, rows)?;
        }
        if input.read(&mut [0])? != 0 || self.folder(&self.root).is_none() {
            return Err(invalid());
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
        index.save(&path, "serial", &|| false).unwrap();
        let restored = fresh().load(&path, "serial", &|| false).unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored.checkpoint, index.checkpoint);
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
