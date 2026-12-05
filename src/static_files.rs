use crate::output::{Contents, OutputPath};
use crate::pipeline::{Produces, Render, Route};
use crate::source::{FileSource, SourceFile};
use bevy_app::{App, Plugin};
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::error::Result;
use bevy_ecs::query::With;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_ecs::system::{Commands, Query};
use std::any::type_name;
use std::fs;
use std::path::Component as PathComponent;

/// Copies every file matching the glob into the site unchanged.
///
/// A file keeps its path below the pattern's base, the part before the first wildcard:
/// with `static/**/*`, `static/css/site.css` becomes `/css/site.css`. A pattern without
/// wildcards places its file at the root.
pub struct StaticFiles {
    pattern: String,
    mount: String,
}

impl StaticFiles {
    /// Glob syntax, as in [`FileSource`]
    pub fn new(pattern: impl Into<String>) -> Self {
        StaticFiles {
            pattern: pattern.into(),
            mount: "/".to_owned(),
        }
    }

    /// Places the files below this path instead of the root, e.g. `/assets/`.
    pub fn at(mut self, mount: impl AsRef<str>) -> Self {
        let mount = mount.as_ref().trim_matches('/');
        self.mount = if mount.is_empty() {
            "/".to_owned()
        } else {
            format!("/{mount}/")
        };
        self
    }
}

impl Plugin for StaticFiles {
    fn build(&self, app: &mut App) {
        if !app.world().contains_resource::<StaticFilesAdded>() {
            app.init_resource::<StaticFilesAdded>()
                .add_systems(Route, route_static_files)
                .add_systems(
                    Render,
                    read_static_files.in_set(Produces::<Contents>::default()),
                );
        }
        app.add_plugins(FileSource::new(
            self.pattern.clone(),
            StaticFile {
                pattern: self.pattern.clone(),
                mount: self.mount.clone(),
            },
        ));
    }

    fn is_unique(&self) -> bool {
        false
    }
}

#[derive(bevy_ecs::resource::Resource, Default)]
struct StaticFilesAdded;

/// Marks an entity whose file is copied into the site by [`StaticFiles`].
#[derive(Component, Clone, Debug)]
pub struct StaticFile {
    pattern: String,
    mount: String,
}

fn route_static_files(
    files: Query<(Entity, &SourceFile, &StaticFile)>,
    mut commands: Commands,
) -> Result {
    let mut problems = vec![];
    for (entity, file, static_file) in &files {
        let static_matches: Vec<&str> = file
            .matches
            .iter()
            .filter(|source| source.bundle == type_name::<StaticFile>())
            .map(|source| source.pattern.as_str())
            .collect();
        if static_matches.len() > 1 {
            problems.push(format!(
                "{} is matched by several StaticFiles: {}",
                file.path.display(),
                static_matches.join(", ")
            ));
            continue;
        }
        let Some(source) = file
            .matches
            .iter()
            .find(|source| source.pattern == static_file.pattern)
        else {
            continue;
        };
        let segments: Result<Vec<&str>, &str> = source
            .relative
            .components()
            .map(|component| match component {
                PathComponent::Normal(segment) => segment.to_str().ok_or("the path is not UTF-8"),
                _ => Err("the path is not a plain relative path"),
            })
            .collect();
        match segments {
            Ok(segments) => {
                commands.entity(entity).insert(OutputPath::new(format!(
                    "{}{}",
                    static_file.mount,
                    segments.join("/")
                )));
            }
            Err(reason) => problems.push(format!("{}: {reason}", file.path.display())),
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n").into())
    }
}

fn read_static_files(
    files: Query<(Entity, &SourceFile), With<StaticFile>>,
    mut commands: Commands,
) -> Result {
    let mut problems = vec![];
    for (entity, file) in &files {
        match fs::read(&file.path) {
            Ok(bytes) => {
                commands.entity(entity).insert(Contents(bytes));
            }
            Err(error) => problems.push(format!("{}: {error}", file.path.display())),
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n").into())
    }
}
