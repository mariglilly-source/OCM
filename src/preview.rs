//! 오른쪽 미리보기 패널에 띄울 내용을 파일에서 읽어 온다.

use crate::{tr, trf};
use crate::{
    Result,
    media::{self, Kind, Target},
    quiet, usable_path,
    zipread::Zip,
};
use image::RgbaImage;
use std::{
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    process::Command,
};

const MAX_TEXT: usize = 400 * 1024;
const MAX_PAGES: usize = 40;

pub struct MediaInfo {
    pub duration: f32,
    /// 영상이면 재생에 쓸 크기(가로, 세로). 소리 파일이면 없음.
    pub video: Option<(u32, u32)>,
    /// 영상의 첫 장면, 소리 파일의 파형 그림.
    pub still: Option<RgbaImage>,
}

pub enum Doc {
    Frames(Vec<(RgbaImage, u32)>),
    /// 그린 쪽과 문서의 전체 쪽수.
    Pages(Vec<RgbaImage>, usize),
    Slides {
        cover: Option<RgbaImage>,
        slides: Vec<Vec<String>>,
    },
    /// 글과, 길어서 잘렸는지.
    Text(String, bool),
    Media(MediaInfo),
    Other,
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub fn is_audio(path: &Path) -> bool {
    matches!(
        extension(path).as_str(),
        "mp3" | "wav" | "m4a" | "flac" | "ogg" | "aac" | "opus" | "wma"
    )
}

/// PATH에서 ffmpeg 계열 도구를 찾는다.
pub fn tool(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
        .find(|path| path.is_file())
}

pub fn load(path: &Path, cache: &Path) -> Result<Doc> {
    let path = usable_path(path)?;
    let kind = extension(&path);
    if is_audio(&path) || media::kind(&path) == Kind::Video {
        return media_info(&path).map(Doc::Media);
    }
    match kind.as_str() {
        "pdf" => pdf(&path, cache),
        "pptx" => slides(&path),
        "docx" => {
            let xml = String::from_utf8_lossy(&Zip::open(&path)?.read("word/document.xml")?).into_owned();
            let text = paragraphs(&xml, "w").join("\n\n");
            Ok(Doc::Text(text, false))
        }
        _ if media::kind(&path) == Kind::Image => {
            media::preview_frames(&Target::Local(path), Kind::Image).map(Doc::Frames)
        }
        _ => text(&path),
    }
}

fn text(path: &Path) -> Result<Doc> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_TEXT as u64 + 1)
        .read_to_end(&mut bytes)?;
    let cut = bytes.len() > MAX_TEXT;
    bytes.truncate(MAX_TEXT);
    if bytes.contains(&0) {
        return Ok(Doc::Other);
    }
    Ok(Doc::Text(String::from_utf8_lossy(&bytes).into_owned(), cut))
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// `<a:p>`(슬라이드)나 `<w:p>`(문서) 문단마다 글자를 모은다.
fn paragraphs(xml: &str, prefix: &str) -> Vec<String> {
    let run = regex::Regex::new(&format!(r"<{prefix}:t(?: [^>]*)?>([^<]*)</{prefix}:t>")).unwrap();
    xml.split(&format!("</{prefix}:p>"))
        .map(|block| {
            run.captures_iter(block)
                .map(|found| unescape(&found[1]))
                .collect::<String>()
        })
        .filter(|line| !line.trim().is_empty())
        .collect()
}

fn slides(path: &Path) -> Result<Doc> {
    let mut zip = Zip::open(path)?;
    let cover = zip
        .read("docProps/thumbnail.jpeg")
        .ok()
        .and_then(|bytes| media::decode(Cursor::new(bytes)).ok())
        .map(|image| image.into_rgba8());
    let mut numbers: Vec<usize> = zip
        .names()
        .filter_map(|name| name.strip_prefix("ppt/slides/slide")?.strip_suffix(".xml")?.parse().ok())
        .collect();
    numbers.sort_unstable();
    let mut slides = Vec::new();
    for number in numbers {
        let xml = zip.read(&format!("ppt/slides/slide{number}.xml"))?;
        slides.push(paragraphs(&String::from_utf8_lossy(&xml), "a"));
    }
    Ok(Doc::Slides { cover, slides })
}

fn stamp(path: &Path) -> String {
    let meta = fs::metadata(path).ok();
    let time = meta
        .as_ref()
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |time| time.as_secs());
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let text = format!("{}|{}|{time}", path.display(), meta.map_or(0, |meta| meta.len()));
    for byte in text.bytes() {
        hash = (hash ^ byte as u64).wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// 운영체제에 들어 있는 PDF 기능으로 쪽마다 PNG를 만든다. 결과는 `cache` 아래에 남겨 다음에 다시 쓴다.
fn pdf(path: &Path, cache: &Path) -> Result<Doc> {
    let folder = cache.join(format!("pdf-{}", stamp(path)));
    let done = folder.join("pages.txt");
    if !done.is_file() {
        fs::create_dir_all(&folder)?;
        let mut command = crate::platform::pdf(&cache.join(crate::platform::PDF_FILE))?;
        command
            .arg(path)
            .arg(&folder)
            .arg(MAX_PAGES.to_string());
        let output = quiet(&mut command).output()?;
        if !done.is_file() {
            let reason = String::from_utf8_lossy(&output.stderr);
            return Err(trf!("PDF를 그리지 못했습니다. {}", "Could not render the PDF. {}", crate::shorten(reason.trim(), 160)).into());
        }
    }
    let counts = fs::read_to_string(&done)?;
    let mut counts = counts.split_whitespace().filter_map(|value| value.parse::<usize>().ok());
    let (drawn, total) = (counts.next().unwrap_or(0), counts.next().unwrap_or(0));
    let mut pages = Vec::new();
    for index in 0..drawn {
        let file = fs::File::open(folder.join(format!("p{index}.png")))?;
        pages.push(media::decode(std::io::BufReader::new(file))?.into_rgba8());
    }
    Ok(Doc::Pages(pages, total))
}

fn media_info(path: &Path) -> Result<MediaInfo> {
    let probe = tool("ffprobe").ok_or(tr("FFmpeg(ffprobe)을 찾을 수 없습니다.", "FFmpeg (ffprobe) not found."))?;
    let ffmpeg = tool("ffmpeg").ok_or(tr("FFmpeg을 찾을 수 없습니다.", "FFmpeg not found."))?;
    let mut command = Command::new(probe);
    command
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration:stream=codec_type,width,height",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(path);
    let report = String::from_utf8_lossy(&media::read_command(&mut command)?).into_owned();
    let value = |key: &str| {
        report
            .lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('=')?.trim().parse::<f32>().ok())
    };
    let duration = value("duration").unwrap_or(0.0).max(0.0);
    let audio = is_audio(path);
    let video = match (audio, value("width"), value("height")) {
        (false, Some(width), Some(height)) if width >= 2.0 && height >= 2.0 => {
            let scale = (720.0 / width).min(480.0 / height).min(1.0);
            let even = |side: f32| (((side * scale) as u32) / 2 * 2).max(2);
            Some((even(width), even(height)))
        }
        _ => None,
    };
    let mut still = Command::new(ffmpeg);
    still.args(["-nostdin", "-v", "error", "-i"]).arg(path);
    match video {
        Some((width, height)) => still.args(["-an", "-sn", "-frames:v", "1", "-vf"]).arg(format!("scale={width}:{height}")),
        None => still.args([
            "-filter_complex",
            "showwavespic=s=960x200:colors=0x8ab4ff",
            "-frames:v",
            "1",
        ]),
    };
    still.args(["-c:v", "png", "-f", "image2pipe", "pipe:1"]);
    let still = media::read_command(&mut still)
        .ok()
        .and_then(|bytes| media::decode(Cursor::new(bytes)).ok())
        .map(|image| image.into_rgba8());
    Ok(MediaInfo {
        duration,
        video,
        still,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 운영체제의 PDF 기능으로 실제로 그려 본다.
    #[test]
    fn pdf_pages_are_drawn() {
        let folder = std::env::temp_dir().join(format!("ocm-pdf-{}", crate::store::id()));
        fs::create_dir_all(&folder).unwrap();
        let mut file = String::from("%PDF-1.4\n");
        let mut places = Vec::new();
        let draw = "1 0 0 rg 0 0 100 200 re f";
        for body in [
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 5 0 R >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] >>".into(),
            format!("<< /Length {} >>\nstream\n{draw}\nendstream", draw.len()),
        ] {
            places.push(file.len());
            file.push_str(&format!("{} 0 obj\n{body}\nendobj\n", places.len()));
        }
        let table = file.len();
        file.push_str("xref\n0 6\n0000000000 65535 f \n");
        for place in places {
            file.push_str(&format!("{place:010} 00000 n \n"));
        }
        file.push_str(&format!("trailer << /Size 6 /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n"));
        let path = folder.join("두 쪽.pdf");
        fs::write(&path, file).unwrap();
        let Doc::Pages(pages, total) = load(&path, &folder.join("cache")).unwrap() else {
            panic!("쪽 그림이 아닙니다");
        };
        assert_eq!((pages.len(), total), (2, 2));
        let (wide, tall) = pages[0].dimensions();
        assert!(wide >= 1000 && wide == tall, "{wide}x{tall}");
        let left = pages[0].get_pixel(wide / 4, tall / 2).0;
        let right = pages[0].get_pixel(wide * 3 / 4, tall / 2).0;
        assert!(left[0] > 200 && left[1] < 80 && right[1] > 200, "{left:?} {right:?}");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn slide_and_document_text_is_read_by_paragraph() {
        let xml = "<a:p><a:r><a:t>제목 &amp; 부제</a:t></a:r></a:p><a:p><a:r><a:t>둘째</a:t></a:r><a:r><a:t xml:space=\"preserve\"> 줄</a:t></a:r></a:p><a:p></a:p>";
        assert_eq!(paragraphs(xml, "a"), ["제목 & 부제", "둘째 줄"]);
        assert_eq!(paragraphs("<w:p><w:r><w:t>본문</w:t></w:r></w:p>", "w"), ["본문"]);
    }

    #[test]
    fn plain_text_opens_and_binary_does_not() {
        let folder = std::env::temp_dir().join(format!("ocm-preview-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("note.md"), "# 메모").unwrap();
        fs::write(folder.join("blob.dat"), [1_u8, 0, 2]).unwrap();
        assert!(matches!(load(&folder.join("note.md"), &folder).unwrap(), Doc::Text(text, false) if text == "# 메모"));
        assert!(matches!(load(&folder.join("blob.dat"), &folder).unwrap(), Doc::Other));
    }
}
