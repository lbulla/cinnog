use crate::pipeline::Source;
use bevy_app::{App, Plugin};
use bevy_ecs::bundle::Bundle;
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::error::Result;
use bevy_ecs::resource::Resource;
use bevy_ecs::system::{Commands, EntityCommands, Res, ResMut};
use globset::{GlobBuilder, GlobMatcher};
use std::any::type_name;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::{fs, io};

/// Spawns an entity with a [`SourceFile`] and the given bundle for every file matching the glob.
///
/// Patterns are relative to the working directory. A file matched by several sources becomes a
/// single entity with all their bundles.
pub struct FileSource<B: Bundle + Clone> {
    pattern: String,
    bundle: B,
}

impl<B: Bundle + Clone> FileSource<B> {
    /// Glob syntax, e.g. `blog/**/*.md` or `about.md`
    pub fn new(pattern: impl Into<String>, bundle: B) -> Self {
        FileSource {
            pattern: pattern.into(),
            bundle,
        }
    }
}

impl<B: Bundle + Clone> Plugin for FileSource<B> {
    fn build(&self, app: &mut App) {
        if !app.world().contains_resource::<FileSources>() {
            app.init_resource::<FileSources>()
                .init_resource::<SourceIndex>()
                .add_systems(Source, spawn_source_files);
        }
        let bundle = self.bundle.clone();
        let source = FileSourceConfig {
            pattern: Pattern::parse(&self.pattern),
            bundle_name: type_name::<B>(),
            insert_bundle: Box::new(move |entity| {
                entity.insert(bundle.clone());
            }),
        };
        app.world_mut().resource_mut::<FileSources>().0.push(source);
    }

    fn is_unique(&self) -> bool {
        false
    }
}

/// A file on disk that this entity was created from.
#[derive(Component, Clone, Debug)]
pub struct SourceFile {
    /// As found by the walk, e.g. `blog/2024/hello.md`
    pub path: PathBuf,
    /// One entry per [`FileSource`] that matched this file
    pub matches: Vec<SourceMatch>,
}

/// How a [`FileSource`] matched a [`SourceFile`].
#[derive(Clone, Debug)]
pub struct SourceMatch {
    /// The glob of the source
    pub pattern: String,
    /// The part of the pattern before the first wildcard, e.g. `blog` for `blog/**/*.md`
    pub base: PathBuf,
    /// The file path relative to `base`, e.g. `2024/hello.md`
    pub relative: PathBuf,
    /// Type name of the bundle the source inserted
    pub bundle: &'static str,
}

impl SourceFile {
    /// The file path relative to the most specific matching source.
    pub fn relative(&self) -> &Path {
        self.matches
            .iter()
            .max_by_key(|source| source.base.components().count())
            .map_or(&self.path, |source| &source.relative)
    }

    /// The file name without its extension.
    pub fn stem(&self) -> &str {
        self.path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
    }

    /// Whether the file has the given extension.
    pub fn has_extension(&self, extension: &str) -> bool {
        self.path.extension().is_some_and(|ext| ext == extension)
    }
}

/// Maps file paths to the entities created from them.
#[derive(Resource, Default, Debug)]
pub struct SourceIndex(pub(crate) HashMap<PathBuf, Entity>);

impl SourceIndex {
    /// The entity created from the file at `path`, as written in [`SourceFile::path`].
    pub fn get(&self, path: impl AsRef<Path>) -> Option<Entity> {
        self.0.get(path.as_ref()).copied()
    }
}

#[derive(Resource, Default)]
pub(crate) struct FileSources(pub(crate) Vec<FileSourceConfig>);

pub(crate) struct FileSourceConfig {
    pub(crate) pattern: Pattern,
    bundle_name: &'static str,
    insert_bundle: Box<dyn Fn(&mut EntityCommands) + Send + Sync>,
}

pub(crate) struct Pattern {
    original: String,
    pub(crate) base: PathBuf,
    pub(crate) matcher: Matcher,
}

pub(crate) enum Matcher {
    File(PathBuf),
    Glob {
        glob: GlobMatcher,
        /// Whether matches can be in subdirectories of the base
        #[cfg_attr(not(feature = "serve"), allow(dead_code))]
        nested: bool,
    },
}

impl Pattern {
    fn parse(pattern: &str) -> Self {
        let is_glob = |segment: &str| segment.contains(['*', '?', '[', '{']);
        let segments: Vec<&str> = pattern.split('/').collect();
        let Some(first_glob) = segments.iter().position(|segment| is_glob(segment)) else {
            let path = Path::new(pattern);
            return Pattern {
                original: pattern.to_owned(),
                base: path.parent().unwrap_or(Path::new("")).to_path_buf(),
                matcher: Matcher::File(path.file_name().map(PathBuf::from).unwrap_or_default()),
            };
        };
        let remainder = segments[first_glob..].join("/");
        let glob = GlobBuilder::new(&remainder)
            .literal_separator(true)
            .build()
            .unwrap_or_else(|error| panic!("invalid FileSource pattern `{pattern}`: {error}"));
        Pattern {
            original: pattern.to_owned(),
            base: segments[..first_glob].join("/").into(),
            matcher: Matcher::Glob {
                glob: glob.compile_matcher(),
                nested: remainder.contains('/') || remainder.contains("**"),
            },
        }
    }

    /// `base`, or the working directory if it is empty
    pub(crate) fn root(&self) -> &Path {
        if self.base.as_os_str().is_empty() {
            Path::new(".")
        } else {
            &self.base
        }
    }

    /// Relative to `base`
    fn matching_files(&self) -> io::Result<Vec<PathBuf>> {
        match &self.matcher {
            Matcher::File(name) if self.base.join(name).is_file() => Ok(vec![name.clone()]),
            Matcher::File(name) => Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("`{}` is not a file", self.base.join(name).display()),
            )),
            Matcher::Glob { glob, .. } => {
                let mut files = vec![];
                walk(self.root(), Path::new(""), &mut files)?;
                files.retain(|file| glob.is_match(file));
                Ok(files)
            }
        }
    }
}

pub(crate) fn walk(directory: &Path, relative: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    let mut entries = fs::read_dir(directory)
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", directory.display())))?
        .collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let relative = relative.join(entry.file_name());
        let path = entry.path();
        if path.is_dir() {
            walk(&path, &relative, files)?;
        } else {
            files.push(relative);
        }
    }
    Ok(())
}

fn spawn_source_files(
    sources: Res<FileSources>,
    mut index: ResMut<SourceIndex>,
    mut commands: Commands,
) -> Result {
    let mut matched: BTreeMap<PathBuf, Vec<(&FileSourceConfig, SourceMatch)>> = BTreeMap::new();
    let mut problems = vec![];
    for source in &sources.0 {
        let files = match source.pattern.matching_files() {
            Ok(files) => files,
            Err(error) => {
                problems.push(format!("FileSource `{}`: {error}", source.pattern.original));
                continue;
            }
        };
        for relative in files {
            let source_match = SourceMatch {
                pattern: source.pattern.original.clone(),
                base: source.pattern.base.clone(),
                relative,
                bundle: source.bundle_name,
            };
            matched
                .entry(source_match.base.join(&source_match.relative))
                .or_default()
                .push((source, source_match));
        }
    }
    if !problems.is_empty() {
        return Err(problems.join("\n").into());
    }

    for (path, sources) in matched {
        let entity = *index
            .0
            .entry(path.clone())
            .or_insert_with(|| commands.spawn_empty().id());
        let mut entity = commands.entity(entity);
        for (source, _) in &sources {
            (source.insert_bundle)(&mut entity);
        }
        entity.insert(SourceFile {
            path,
            matches: sources.into_iter().map(|(_, source)| source).collect(),
        });
    }
    Ok(())
}
