#![forbid(unsafe_code)]
#![deny(missing_docs)]
//! Cinnog is an experimental static site generator with Bevy ECS as its data layer.
//!
//! Add the [`CinnogPlugin`] to a Bevy [`App`](bevy_app::App) and add systems to its phases:
//! [`Source`], [`Transform`], [`Route`], [`Render`] and [`Emit`].

/// Structured data and its typed extraction.
pub mod data;
#[cfg(feature = "leptos")]
mod datalayer;
/// Plugins for file formats.
pub mod formats;
/// Filling and preparing the datalayer for site generation.
#[cfg(feature = "generator")]
pub mod generator;
/// Outputs of the site.
pub mod output;
/// The build phases and the core plugin.
pub mod pipeline;
mod problems;
/// Bringing files into the data layer.
pub mod source;
/// Access to the ECS world
#[cfg(feature = "leptos")]
pub mod world;

pub use data::{Data, Extract, Html};
pub use output::{Contents, OutputDir, OutputPath};
pub use pipeline::{CinnogPlugin, Emit, Produces, Render, Route, Source, Transform};
pub use source::{FileSource, SourceFile, SourceIndex};

/// Commonly used types.
pub mod prelude {
    pub use crate::data::{Data, Extract, Html};
    #[cfg(feature = "markdown")]
    pub use crate::formats::markdown::{Markdown, MarkdownPlugin};
    #[cfg(feature = "ron")]
    pub use crate::formats::ron::RonPlugin;
    pub use crate::output::{Contents, OutputDir, OutputPath};
    pub use crate::pipeline::{CinnogPlugin, Emit, Produces, Render, Route, Source, Transform};
    pub use crate::source::{FileSource, SourceFile, SourceIndex};
}

#[cfg(feature = "leptos")]
mod context;
#[cfg(feature = "leptos")]
pub use context::{expect_resource, run_system, run_system_with_input, use_resource};
