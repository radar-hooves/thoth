//! Screenshots and slides added to a meeting: files in `images/` in its folder,
//! named by the time they belong to, so there is nothing else to keep in step.

use std::path::{Path, PathBuf};

use crate::error::Error;

const MAX_BYTES: usize = 20 << 20;

#[derive(Debug, Clone)]
pub struct Image {
    pub name: String,
    /// Seconds from the start of the meeting.
    pub at: u64,
    pub path: PathBuf,
    pub mime: &'static str,
}

/// The extension and type the bytes themselves say they are.
fn kind(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(("png", "image/png"))
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(("jpg", "image/jpeg"))
    } else if bytes.starts_with(b"GIF8") {
        Some(("gif", "image/gif"))
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some(("webp", "image/webp"))
    } else {
        None
    }
}

fn mime(extension: &str) -> Option<&'static str> {
    match extension {
        "png" => Some("image/png"),
        "jpg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

/// Store `bytes` in the meeting folder `dir`, returning the new file's name.
pub fn add(dir: &Path, at: u64, bytes: &[u8]) -> Result<String, Error> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::Other("Images can be at most 20 MB".into()));
    }
    let Some((extension, _)) = kind(bytes) else {
        return Err(Error::Other(
            "That is not a PNG, JPEG, GIF or WebP image".into(),
        ));
    };
    let folder = dir.join("images");
    let name = format!("{at:06}-{}.{extension}", uuid::Uuid::new_v4().simple());
    std::fs::create_dir_all(&folder)
        .and_then(|()| std::fs::write(folder.join(&name), bytes))
        .map_err(|e| Error::Other(format!("Failed to save the image: {e}")))?;
    Ok(name)
}

/// In time order. Anything not named the way [`add`] names it is ignored.
pub fn list(dir: &Path) -> Vec<Image> {
    let mut images: Vec<Image> = std::fs::read_dir(dir.join("images"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let (stem, extension) = name.rsplit_once('.')?;
            Some(Image {
                at: stem.split_once('-')?.0.parse().ok()?,
                mime: mime(extension)?,
                path: entry.path(),
                name,
            })
        })
        .collect();
    images.sort_by(|a, b| (a.at, &a.name).cmp(&(b.at, &b.name)));
    images
}

/// Only a listed name is ever removed.
pub fn remove(dir: &Path, name: &str) -> Result<(), Error> {
    let image = list(dir)
        .into_iter()
        .find(|i| i.name == name)
        .ok_or_else(|| Error::Other("No such image".into()))?;
    std::fs::remove_file(image.path)
        .map_err(|e| Error::Other(format!("Failed to delete the image: {e}")))
}

fn reference(number: usize, name: &str) -> String {
    format!("![image {number}](images/{name})")
}

/// Add an image under a "Slides" heading at the end of the notes.
pub fn append(notes: &str, number: usize, name: &str) -> String {
    let heading = if notes.lines().any(|l| l.trim() == "## Slides") {
        ""
    } else {
        "## Slides\n\n"
    };
    format!(
        "{}\n\n{heading}{}\n",
        notes.trim_end(),
        reference(number, name)
    )
}

/// Turn the model's `[image N]` markers into the images, and keep any it dropped.
pub fn place(notes: &str, images: &[Image]) -> String {
    let mut out = notes.to_string();
    let mut dropped = Vec::new();
    for (i, image) in images.iter().enumerate() {
        let number = i + 1;
        let markers = [format!("[image {number}]"), format!("[Image {number}]")];
        if markers.iter().any(|m| out.contains(m)) {
            for marker in markers {
                out = out.replace(&marker, &reference(number, &image.name));
            }
        } else {
            dropped.push((number, &image.name));
        }
    }
    for (number, name) in dropped {
        out = append(&out, number, name);
    }
    out
}

/// Take a deleted image's references out of the notes.
pub fn strip(notes: &str, name: &str) -> String {
    let end = format!("](images/{name})");
    let mut out = notes.to_string();
    while let Some(tail) = out.find(&end) {
        let Some(start) = out[..tail].rfind("![") else {
            break;
        };
        out.replace_range(start..tail + end.len(), "");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

    #[test]
    fn keeps_only_images_in_time_order() {
        let dir = tempfile::tempdir().unwrap();
        assert!(add(dir.path(), 1, b"<svg onload=x>").is_err());
        let late = add(dir.path(), 90, PNG).unwrap();
        let early = add(dir.path(), 5, PNG).unwrap();
        std::fs::write(dir.path().join("images/notes.txt"), "x").unwrap();
        let names: Vec<_> = list(dir.path()).into_iter().map(|i| i.name).collect();
        assert_eq!(names, [early, late.clone()]);
        assert!(remove(dir.path(), "../notes.md").is_err());
        remove(dir.path(), &late).unwrap();
        assert_eq!(list(dir.path()).len(), 1);
    }

    #[test]
    fn every_image_reaches_the_notes() {
        let image = |name: &str| Image {
            name: name.into(),
            at: 0,
            path: PathBuf::new(),
            mime: "image/png",
        };
        let notes = place("- Budget [image 1]\n", &[image("a.png"), image("b.png")]);
        assert_eq!(
            notes,
            "- Budget ![image 1](images/a.png)\n\n## Slides\n\n![image 2](images/b.png)\n"
        );
        assert_eq!(
            strip(&notes, "a.png"),
            "- Budget \n\n## Slides\n\n![image 2](images/b.png)\n"
        );
    }
}
