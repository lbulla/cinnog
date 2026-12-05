#![forbid(unsafe_code)]
#![deny(missing_docs)]
//! Cinnog is an experimental static site generator with Bevy ECS as its data layer.
//!
//! Add the [`CinnogPlugin`] to a Bevy [`App`](bevy_app::App) and add systems to its phases:
//! [`Source`], [`Transform`], [`Route`], [`Render`] and [`Emit`].

/// Structured data and its typed extraction.
pub mod data;
/// Plugins for file formats.
pub mod formats;
/// Rendering Leptos components into pages.
#[cfg(feature = "leptos-ssr")]
pub mod leptos_ssr;
/// Outputs of the site.
pub mod output;
/// The build phases and the core plugin.
pub mod pipeline;
mod problems;
/// A development server for the built site.
#[cfg(feature = "serve")]
pub mod serve;
/// Bringing files into the data layer.
pub mod source;
/// Copying files into the site unchanged.
pub mod static_files;
#[cfg(feature = "serve")]
mod watch;

pub use data::{Data, Extract, Html};
pub use output::{Contents, OutputDir, OutputPath};
pub use pipeline::{CinnogPlugin, Emit, Produces, Render, Route, Source, Transform};
pub use source::{FileSource, SourceFile, SourceIndex};
pub use static_files::StaticFiles;

/// Commonly used types.
pub mod prelude {
    pub use crate::data::{Data, Extract, Html};
    #[cfg(feature = "markdown")]
    pub use crate::formats::markdown::{Markdown, MarkdownPlugin};
    #[cfg(feature = "ron")]
    pub use crate::formats::ron::RonPlugin;
    #[cfg(feature = "leptos-ssr")]
    pub use crate::leptos_ssr::{LeptosPage, LeptosPlugin};
    pub use crate::output::{Contents, OutputDir, OutputPath};
    pub use crate::pipeline::{CinnogPlugin, Emit, Produces, Render, Route, Source, Transform};
    #[cfg(feature = "serve")]
    pub use crate::serve::{ServeAddr, ServePlugin};
    pub use crate::source::{FileSource, SourceFile, SourceIndex};
    pub use crate::static_files::{StaticFile, StaticFiles};
}

#[cfg(feature = "leptos")]
mod context;
#[cfg(feature = "leptos")]
pub use context::{
    expect_page_component, expect_resource, run_system, run_system_with_input, use_page,
    use_page_component, use_resource,
};
