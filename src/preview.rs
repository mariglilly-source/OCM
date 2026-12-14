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
        .map(|folder| folder.join(format!("{name}.exe")))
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

const PDF_SCRIPT: &str = r#"param([string]$Pdf, [string]$Out, [int]$Max)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$null = [Windows.Storage.StorageFile, Windows.Storage, ContentType = WindowsRuntime]
$null = [Windows.Data.Pdf.PdfDocument, Windows.Data.Pdf, ContentType = WindowsRuntime]
$null = [Windows.Storage.Streams.InMemoryRandomAccessStream, Windows.Storage.Streams, ContentType = WindowsRuntime]
$methods = [System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 }
$asOperation = $methods | Where-Object { $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' } | Select-Object -First 1
$asAction = $methods | Where-Object { $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncAction' } | Select-Object -First 1
function Wait-Operation($operation, $type) { $task = $asOperation.MakeGenericMethod($type).Invoke($null, @($operation)); $task.Wait(); $task.Result }
$file = Wait-Operation ([Windows.Storage.StorageFile]::GetFileFromPathAsync($Pdf)) ([Windows.Storage.StorageFile])
$doc = Wait-Operation ([Windows.Data.Pdf.PdfDocument]::LoadFromFileAsync($file)) ([Windows.Data.Pdf.PdfDocument])
$count = [Math]::Min($doc.PageCount, $Max)
for ($i = 0; $i -lt $count; $i++) {
    $page = $doc.GetPage($i)
    $stream = New-Object Windows.Storage.Streams.InMemoryRandomAccessStream
    $options = New-Object Windows.Data.Pdf.PdfPageRenderOptions
    $options.DestinationWidth = 1100
    $asAction.Invoke($null, @($page.RenderToStreamAsync($stream, $options))).Wait()
    $target = [IO.File]::Create((Join-Path $Out "p$i.png"))
    [System.IO.WindowsRuntimeStreamExtensions]::AsStreamForRead($stream.GetInputStreamAt(0)).CopyTo($target)
    $target.Close()
    $page.Dispose()
}
Set-Content -Path (Join-Path $Out 'pages.txt') -Value "$count $($doc.PageCount)" -Encoding ascii
"#;

/// Windows에 들어 있는 PDF 기능으로 쪽마다 PNG를 만든다. 결과는 `cache` 아래에 남겨 다음에 다시 쓴다.
fn pdf(path: &Path, cache: &Path) -> Result<Doc> {
    let folder = cache.join(format!("pdf-{}", stamp(path)));
    let done = folder.join("pages.txt");
    if !done.is_file() {
        fs::create_dir_all(&folder)?;
        let script = cache.join("pdf-pages.ps1");
        fs::write(&script, PDF_SCRIPT)?;
        let windows = std::env::var_os("WINDIR").map_or_else(|| "C:\\Windows".into(), PathBuf::from);
        let mut command = Command::new(windows.join("System32/WindowsPowerShell/v1.0/powershell.exe"));
        command
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&script)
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
