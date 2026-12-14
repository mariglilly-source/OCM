//! PPTX·DOCX 안의 파일을 꺼내는 작은 ZIP 읽기. 저장(0)과 deflate(8)만 다룬다.

use crate::tr;
use crate::Result;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

const MAX_ENTRY: usize = 48 * 1024 * 1024;

struct Entry {
    name: String,
    method: u16,
    packed: usize,
    size: usize,
    offset: u64,
}

pub struct Zip {
    file: File,
    entries: Vec<Entry>,
}

fn u16_at(bytes: &[u8], at: usize) -> usize {
    u16::from_le_bytes([bytes[at], bytes[at + 1]]) as usize
}

fn u32_at(bytes: &[u8], at: usize) -> usize {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]) as usize
}

impl Zip {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path)?;
        let length = file.metadata()?.len();
        let tail_size = length.min(66 * 1024);
        file.seek(SeekFrom::Start(length - tail_size))?;
        let mut tail = vec![0; tail_size as usize];
        file.read_exact(&mut tail)?;
        let end = (0..tail.len().saturating_sub(21))
            .rev()
            .find(|at| tail[*at..].starts_with(&[0x50, 0x4b, 0x05, 0x06]))
            .ok_or(tr("ZIP 형식이 아닙니다.", "This is not a ZIP file."))?;
        let count = u16_at(&tail, end + 10);
        let size = u32_at(&tail, end + 12);
        let start = u32_at(&tail, end + 16) as u64;
        if start + size as u64 > length || size > MAX_ENTRY {
            return Err(tr("ZIP 목록을 읽을 수 없습니다.", "Could not read the ZIP file list.").into());
        }
        file.seek(SeekFrom::Start(start))?;
        let mut directory = vec![0; size];
        file.read_exact(&mut directory)?;
        let mut entries = Vec::with_capacity(count);
        let mut at = 0;
        while at + 46 <= directory.len() && directory[at..].starts_with(&[0x50, 0x4b, 0x01, 0x02]) {
            let name_len = u16_at(&directory, at + 28);
            let skip = u16_at(&directory, at + 30) + u16_at(&directory, at + 32);
            let Some(name) = directory.get(at + 46..at + 46 + name_len) else {
                break;
            };
            entries.push(Entry {
                name: String::from_utf8_lossy(name).into_owned(),
                method: u16_at(&directory, at + 10) as u16,
                packed: u32_at(&directory, at + 20),
                size: u32_at(&directory, at + 24),
                offset: u32_at(&directory, at + 42) as u64,
            });
            at += 46 + name_len + skip;
        }
        Ok(Self { file, entries })
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|entry| entry.name.as_str())
    }

    pub fn read(&mut self, name: &str) -> Result<Vec<u8>> {
        let entry = self
            .entries
            .iter()
            .find(|entry| entry.name == name)
            .ok_or(tr("ZIP 안에 파일이 없습니다.", "The file is not in the ZIP."))?;
        if entry.size > MAX_ENTRY || entry.packed > MAX_ENTRY {
            return Err(tr("ZIP 안의 파일이 너무 큽니다.", "The file in the ZIP is too large.").into());
        }
        let mut header = [0; 30];
        self.file.seek(SeekFrom::Start(entry.offset))?;
        self.file.read_exact(&mut header)?;
        let skip = u16_at(&header, 26) + u16_at(&header, 28);
        self.file.seek(SeekFrom::Current(skip as i64))?;
        let mut packed = vec![0; entry.packed];
        self.file.read_exact(&mut packed)?;
        match entry.method {
            0 => Ok(packed),
            8 => {
                let mut output = Vec::with_capacity(entry.size);
                flate2::read::DeflateDecoder::new(&packed[..])
                    .take(MAX_ENTRY as u64)
                    .read_to_end(&mut output)?;
                Ok(output)
            }
            _ => Err(tr("지원하지 않는 압축 방식입니다.", "Unsupported compression method.").into()),
        }
    }
}
