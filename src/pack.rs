//! 설치 관리자 뒤에 붙이는 파일 묶음. 파일마다 deflate로 줄여 이어 쓰고, 끝에 목록을 둔다.

use crate::{tr, trf};
use crate::Result;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

const MAGIC: &[u8; 8] = b"OCMPACK1";

#[derive(Clone, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    pub offset: u64,
    pub packed: u64,
    pub size: u64,
}

/// `out`의 현재 끝에 파일 묶음을 덧붙인다.
pub fn append(out: &mut File, files: &[(String, std::path::PathBuf)]) -> Result<()> {
    let mut items = Vec::new();
    for (name, path) in files {
        let offset = out.seek(SeekFrom::End(0))?;
        let mut source = File::open(path)?;
        let size = source.metadata()?.len();
        let mut encoder = flate2::write::DeflateEncoder::new(&mut *out, flate2::Compression::new(6));
        std::io::copy(&mut source, &mut encoder)?;
        encoder.finish()?;
        let end = out.seek(SeekFrom::End(0))?;
        items.push(Item {
            name: name.clone(),
            offset,
            packed: end - offset,
            size,
        });
    }
    let index = serde_json::to_vec(&items)?;
    out.write_all(&index)?;
    out.write_all(&(index.len() as u64).to_le_bytes())?;
    out.write_all(MAGIC)?;
    Ok(())
}

/// 묶음이 붙어 있으면 목록을 돌려준다. 없으면 빈 목록.
pub fn list(file: &mut File) -> Result<Vec<Item>> {
    let length = file.metadata()?.len();
    if length < 16 {
        return Ok(Vec::new());
    }
    let mut tail = [0; 16];
    file.seek(SeekFrom::Start(length - 16))?;
    file.read_exact(&mut tail)?;
    if &tail[8..] != MAGIC {
        return Ok(Vec::new());
    }
    let size = u64::from_le_bytes(tail[..8].try_into().unwrap());
    if size > length - 16 || size > 4 * 1024 * 1024 {
        return Err(tr("설치 파일 목록이 손상되었습니다.", "The list of install files is damaged.").into());
    }
    let mut index = vec![0; size as usize];
    file.seek(SeekFrom::Start(length - 16 - size))?;
    file.read_exact(&mut index)?;
    Ok(serde_json::from_slice(&index)?)
}

pub fn extract(file: &mut File, item: &Item, to: &Path) -> Result<()> {
    file.seek(SeekFrom::Start(item.offset))?;
    let mut decoder = flate2::read::DeflateDecoder::new(file.take(item.packed));
    let mut output = File::create(to)?;
    let written = std::io::copy(&mut decoder, &mut output)?;
    if written != item.size {
        return Err(trf!("{} 파일이 온전하지 않습니다.", "{} is incomplete or damaged.", item.name).into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appended_files_come_back_unchanged() {
        let folder = std::env::temp_dir().join(format!("ocm-pack-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        let (first, second) = (folder.join("a.txt"), folder.join("b.bin"));
        std::fs::write(&first, "안녕 ".repeat(500)).unwrap();
        std::fs::write(&second, [7_u8; 3000]).unwrap();
        let host = folder.join("host.exe");
        std::fs::write(&host, b"program bytes").unwrap();
        let mut out = std::fs::OpenOptions::new().read(true).write(true).open(&host).unwrap();
        append(&mut out, &[("a.txt".into(), first.clone()), ("dir/b.bin".into(), second)]).unwrap();
        let items = list(&mut out).unwrap();
        assert_eq!(items.len(), 2);
        assert!(items[0].packed < items[0].size);
        let copy = folder.join("copy.txt");
        extract(&mut out, &items[0], &copy).unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), std::fs::read(&first).unwrap());
        assert!(list(&mut File::open(&first).unwrap()).unwrap().is_empty());
    }
}
