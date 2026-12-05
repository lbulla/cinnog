use crate::output::OutputDir;
use crate::source::{FileSources, Matcher, Pattern, SourceIndex, walk};
use bevy_ecs::world::World;
use notify_debouncer_full::notify::event::ModifyKind;
use notify_debouncer_full::notify::{self, EventKind, RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{
    DebounceEventResult, DebouncedEvent, Debouncer, RecommendedCache, new_debouncer,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf, absolute};
use std::sync::mpsc::Sender;
use std::time::Duration;

pub(crate) type SourceWatcher = Debouncer<RecommendedWatcher, RecommendedCache>;

/// Watches the directories every [`FileSource`](crate::FileSource) pattern can match in.
pub(crate) fn watch_sources(
    world: &World,
    events: Sender<DebounceEventResult>,
) -> notify::Result<SourceWatcher> {
    let mut directories: BTreeMap<&Path, RecursiveMode> = BTreeMap::new();
    for pattern in patterns(world) {
        let mode = match pattern.matcher {
            Matcher::Glob { nested: true, .. } => RecursiveMode::Recursive,
            _ => RecursiveMode::NonRecursive,
        };
        let watched = directories.entry(pattern.root()).or_insert(mode);
        if mode == RecursiveMode::Recursive {
            *watched = mode;
        }
    }
    let mut watcher = new_debouncer(Duration::from_millis(100), None, events)?;
    for (directory, mode) in directories {
        watcher.watch(directory, mode)?;
    }
    Ok(watcher)
}

/// Whether any of the events changes which files the sources match, or their contents.
pub(crate) fn affect_sources(world: &World, events: &[DebouncedEvent]) -> bool {
    events
        .iter()
        .filter(|event| changes_contents(&event.kind))
        .flat_map(|event| &event.paths)
        .any(|path| affects_sources(world, path))
}

/// Reading files during a build reports access events, which must not trigger the next build.
fn changes_contents(kind: &EventKind) -> bool {
    match kind {
        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Any => true,
        EventKind::Modify(modify) => !matches!(modify, ModifyKind::Metadata(_)),
        EventKind::Access(_) | EventKind::Other => false,
    }
}

fn affects_sources(world: &World, path: &Path) -> bool {
    let Ok(path) = absolute(path) else {
        return false;
    };
    if let Some(output) = world.get_resource::<OutputDir>()
        && absolute(output.path()).is_ok_and(|output| path.starts_with(output))
    {
        return false;
    }
    let contained_a_source = world.get_resource::<SourceIndex>().is_some_and(|index| {
        index
            .0
            .keys()
            .filter_map(|source| absolute(source).ok())
            .any(|source| source.starts_with(&path))
    });
    contained_a_source || patterns(world).any(|pattern| could_match(pattern, &path))
}

fn patterns(world: &World) -> impl Iterator<Item = &Pattern> {
    world
        .get_resource::<FileSources>()
        .into_iter()
        .flat_map(|sources| sources.0.iter().map(|source| &source.pattern))
}

fn could_match(pattern: &Pattern, path: &Path) -> bool {
    let Ok(root) = absolute(pattern.root()) else {
        return false;
    };
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    match &pattern.matcher {
        Matcher::File(name) => relative == name,
        Matcher::Glob { glob, .. } => {
            glob.is_match(relative)
                // a directory moved in only reports itself, not the files inside
                || (path.is_dir() && files_in(path).any(|file| glob.is_match(relative.join(file))))
        }
    }
}

fn files_in(directory: &Path) -> impl Iterator<Item = PathBuf> {
    let mut files = vec![];
    let _ = walk(directory, Path::new(""), &mut files);
    files.into_iter()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;
    use bevy_app::App;
    use bevy_ecs::component::Component;
    use std::fs;

    #[derive(Component, Clone)]
    struct Post;

    struct Site {
        dir: tempfile::TempDir,
        app: App,
    }

    impl Site {
        fn new(pattern: &str) -> Site {
            let dir = tempfile::tempdir().unwrap();
            fs::create_dir_all(dir.path().join("blog/2024")).unwrap();
            fs::write(dir.path().join("blog/known.md"), "").unwrap();
            fs::write(dir.path().join("blog/2024/old.md"), "").unwrap();
            let mut app = App::new();
            app.add_plugins((
                CinnogPlugin,
                FileSource::new(format!("{}/{pattern}", dir.path().display()), Post),
            ))
            .insert_resource(OutputDir(dir.path().join("dist")));
            app.update();
            Site { dir, app }
        }

        fn path(&self, path: &str) -> PathBuf {
            self.dir.path().join(path)
        }

        fn affected_by(&self, path: &str) -> bool {
            affects_sources(self.app.world(), &self.path(path))
        }
    }

    #[test]
    fn single_level_globs() {
        let site = Site::new("blog/*.md");
        assert!(site.affected_by("blog/new.md"));
        assert!(site.affected_by("blog/known.md"));
        assert!(!site.affected_by("blog/notes.txt"));
        assert!(!site.affected_by("blog/2025/nested.md"));
        assert!(!site.affected_by("other/new.md"));
    }

    #[test]
    fn nested_globs() {
        let site = Site::new("blog/**/*.md");
        assert!(site.affected_by("blog/new.md"));
        assert!(site.affected_by("blog/2025/nested.md"));
        assert!(!site.affected_by("blog/2025/notes.txt"));
    }

    #[test]
    fn plain_file_paths() {
        let site = Site::new("blog/known.md");
        assert!(site.affected_by("blog/known.md"));
        assert!(!site.affected_by("blog/new.md"));
    }

    #[test]
    fn directories_moved_in_or_out() {
        let site = Site::new("blog/**/*.md");
        fs::create_dir_all(site.path("blog/moved/deep")).unwrap();
        fs::write(site.path("blog/moved/deep/post.md"), "").unwrap();
        fs::create_dir_all(site.path("blog/images")).unwrap();
        fs::write(site.path("blog/images/cat.png"), "").unwrap();
        assert!(site.affected_by("blog/moved"));
        assert!(!site.affected_by("blog/images"));

        fs::remove_dir_all(site.path("blog/2024")).unwrap();
        assert!(site.affected_by("blog/2024"));
    }

    #[test]
    fn output_is_ignored() {
        let site = Site::new("**/*");
        assert!(site.affected_by("blog/new.md"));
        assert!(!site.affected_by("dist/index.html"));
    }

    #[test]
    fn new_files_in_a_watched_directory_are_reported() {
        let site = Site::new("blog/*.md");
        let (sender, events) = std::sync::mpsc::channel();
        let _watcher = watch_sources(site.app.world(), sender).unwrap();

        fs::write(site.path("blog/fresh.md"), "").unwrap();
        assert!(next_batch_affects_sources(&site, &events));

        fs::read_to_string(site.path("blog/known.md")).unwrap();
        fs::write(site.path("blog/notes.txt"), "").unwrap();
        assert!(!next_batch_affects_sources(&site, &events));
    }

    fn next_batch_affects_sources(
        site: &Site,
        events: &std::sync::mpsc::Receiver<DebounceEventResult>,
    ) -> bool {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            if let Ok(Ok(batch)) = events.recv_timeout(Duration::from_millis(200))
                && affect_sources(site.app.world(), &batch)
            {
                return true;
            }
        }
        false
    }
}
