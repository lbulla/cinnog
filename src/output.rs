use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::error::Result;
use bevy_ecs::resource::Resource;
use bevy_ecs::schedule::SystemSet;
use bevy_ecs::system::{Query, Res};
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

/// The URL path of an output.
///
/// Paths ending in `/` are written to `index.html` in that directory, all others to exactly
/// that file: `/blog/hello/` → `blog/hello/index.html`, `/feed.xml` → `feed.xml`.
#[derive(Component, Clone, Debug, PartialEq, Eq, Hash)]
pub struct OutputPath(String);

impl OutputPath {
    /// Adds a leading `/` if missing.
    pub fn new(path: impl Into<String>) -> Self {
        let path = path.into();
        if path.starts_with('/') {
            OutputPath(path)
        } else {
            OutputPath(format!("/{path}"))
        }
    }

    /// The path as used in links.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Relative to the [`OutputDir`].
    pub fn file_path(&self) -> Result<PathBuf, InvalidOutputPath> {
        let invalid = |reason| InvalidOutputPath {
            path: self.0.clone(),
            reason,
        };
        let trimmed = &self.0[1..];
        let is_directory = trimmed.is_empty() || trimmed.ends_with('/');
        let mut file = PathBuf::new();
        for segment in trimmed.split('/').filter(|segment| !segment.is_empty()) {
            match segment {
                "." | ".." => return Err(invalid("contains a `.` or `..` segment")),
                _ if segment.contains('\\') => return Err(invalid("contains a backslash")),
                _ => file.push(segment),
            }
        }
        if trimmed.contains("//") {
            return Err(invalid("contains an empty segment (`//`)"));
        }
        if is_directory {
            file.push("index.html");
        }
        Ok(file)
    }
}

impl fmt::Display for OutputPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// An [`OutputPath`] that would not stay inside the [`OutputDir`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidOutputPath {
    /// The path
    pub path: String,
    /// What is wrong with it
    pub reason: &'static str,
}

impl fmt::Display for InvalidOutputPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid output path `{}`: {}", self.path, self.reason)
    }
}

impl std::error::Error for InvalidOutputPath {}

/// The rendered bytes of an output.
#[derive(Component, Clone, Debug, PartialEq, Eq)]
pub struct Contents(pub Vec<u8>);

impl Contents {
    /// The raw bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl From<Vec<u8>> for Contents {
    fn from(bytes: Vec<u8>) -> Self {
        Contents(bytes)
    }
}

impl From<&[u8]> for Contents {
    fn from(bytes: &[u8]) -> Self {
        Contents(bytes.to_vec())
    }
}

impl From<String> for Contents {
    fn from(text: String) -> Self {
        Contents(text.into_bytes())
    }
}

impl From<&str> for Contents {
    fn from(text: &str) -> Self {
        Contents(text.as_bytes().to_vec())
    }
}

/// Where outputs are written; defaults to `dist`.
///
/// Files in it are never deleted, so outputs that no longer exist stay until it is cleared.
#[derive(Resource, Clone, Debug)]
pub struct OutputDir(pub PathBuf);

impl Default for OutputDir {
    fn default() -> Self {
        OutputDir(PathBuf::from("dist"))
    }
}

impl OutputDir {
    /// The directory
    pub fn path(&self) -> &Path {
        &self.0
    }
}

/// All problems found before writing outputs.
#[derive(Debug)]
pub struct EmitError(pub Vec<String>);

impl fmt::Display for EmitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "failed to write the site:")?;
        for problem in &self.0 {
            writeln!(f, "  - {problem}")?;
        }
        Ok(())
    }
}

impl std::error::Error for EmitError {}

pub(crate) type Outputs<'w, 's> =
    Query<'w, 's, (Entity, &'static OutputPath, Option<&'static Contents>)>;

/// Files relative to the [`OutputDir`], checked to be complete and free of conflicts.
pub(crate) fn collect_files<'a>(
    outputs: &'a Outputs,
) -> Result<HashMap<PathBuf, &'a Contents>, EmitError> {
    let mut problems = vec![];
    let mut files: HashMap<PathBuf, (&OutputPath, &Contents)> = HashMap::new();

    for (entity, path, contents) in outputs {
        let file = match path.file_path() {
            Ok(file) => file,
            Err(error) => {
                problems.push(format!("{error} (entity {entity})"));
                continue;
            }
        };
        let Some(contents) = contents else {
            problems.push(format!(
                "`{path}` has no `Contents`; no renderer handled it (entity {entity})"
            ));
            continue;
        };
        if let Some((other, _)) = files.insert(file.clone(), (path, contents)) {
            problems.push(format!(
                "`{path}` and `{other}` are both written to `{}`",
                file.display()
            ));
        }
    }

    if !problems.is_empty() {
        problems.sort();
        return Err(EmitError(problems));
    }
    Ok(files
        .into_iter()
        .map(|(file, (_, contents))| (file, contents))
        .collect())
}

#[derive(SystemSet, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct WriteToDisk;

pub(crate) fn write_outputs(outputs: Outputs, output_dir: Res<OutputDir>) -> Result {
    for (file, contents) in collect_files(&outputs)? {
        let file = output_dir.path().join(file);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&file, contents.as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> Result<PathBuf, InvalidOutputPath> {
        OutputPath::new(path).file_path()
    }

    #[test]
    fn directory_paths_become_index_files() {
        assert_eq!(file("/").unwrap(), PathBuf::from("index.html"));
        assert_eq!(file("").unwrap(), PathBuf::from("index.html"));
        assert_eq!(
            file("/blog/hello/").unwrap(),
            PathBuf::from("blog/hello/index.html")
        );
    }

    #[test]
    fn file_paths_are_kept() {
        assert_eq!(
            file("/blog/feed.xml").unwrap(),
            PathBuf::from("blog/feed.xml")
        );
        assert_eq!(file("_redirects").unwrap(), PathBuf::from("_redirects"));
    }

    #[test]
    fn leading_slash_is_added() {
        assert_eq!(OutputPath::new("blog/").as_str(), "/blog/");
    }

    #[test]
    fn escaping_paths_are_rejected() {
        assert!(file("/../etc/passwd").is_err());
        assert!(file("/blog/./x").is_err());
        assert!(file("/blog//x").is_err());
        assert!(file("/blog\\x").is_err());
    }
}
