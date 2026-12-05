#![forbid(unsafe_code)]
#![deny(missing_docs)]
//! Cinnog is an experimental static site generator with Bevy ECS as its data layer.
//!
//! Add the [`CinnogPlugin`] to a Bevy [`App`](bevy_app::App) and add systems to its phases:
//! [`Source`], [`Transform`], [`Route`], [`Render`] and [`Emit`].

#[cfg(feature = "leptos")]
mod datalayer;
/// Filling and preparing the datalayer for site generation.
#[cfg(feature = "generator")]
pub mod generator;
/// Load and convert different types of files.
pub mod loaders;
/// Outputs of the site.
pub mod output;
/// The build phases and the core plugin.
pub mod pipeline;
/// Access to the ECS world
#[cfg(feature = "leptos")]
pub mod world;

pub use output::{Contents, OutputDir, OutputPath};
pub use pipeline::{CinnogPlugin, Emit, Produces, Render, Route, Source, Transform};

/// Commonly used types.
pub mod prelude {
    pub use crate::output::{Contents, OutputDir, OutputPath};
    pub use crate::pipeline::{CinnogPlugin, Emit, Produces, Render, Route, Source, Transform};
}

#[cfg(feature = "leptos")]
mod context;
#[cfg(feature = "leptos")]
pub use context::{expect_resource, run_system, run_system_with_input, use_resource};

use bevy_ecs::bundle::Bundle;
use bevy_ecs::component::Component;
use bevy_ecs::system::EntityCommands;
use std::path::Path;

/// The name of the file that this entity represents.
#[derive(Component, Clone, Debug)]
pub struct FileName(pub String);

/// The path of the file that this entity represents.
#[derive(Component, Clone, Debug)]
pub struct FilePath(pub String);

/// Define how to convert data into ECS Components in the datalayer.
pub trait Ingest {
    /// Ingest data into the Datalayer by converting it into ECS Components.
    fn ingest(self, commands: &mut EntityCommands)
    where
        Self: Sized;

    /// Ingest standard ECS Components relating to a file path.
    fn ingest_path(&self, commands: &mut EntityCommands, path: &Path) {
        commands.insert(default_bundle_from_path(path));
    }
}

/// Default components marking an entity as representing a file on the file system with a given
/// [`Path`].
pub fn default_bundle_from_path(path: &Path) -> impl Bundle {
    let path_string = path.to_string_lossy().into_owned();
    let file_ending = path.extension();
    let file_name = if let Some(ending) = file_ending {
        path.file_name().map(|name| {
            name.to_string_lossy()
                .trim_end_matches(&format!(".{}", ending.to_string_lossy().as_ref()))
                .to_owned()
        })
    } else {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
    };

    (
        FileName(file_name.expect("No file name in path")),
        FilePath(path_string),
    )
}
