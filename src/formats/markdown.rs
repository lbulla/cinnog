use crate::data::{Data, Html};
use crate::pipeline::{Produces, Transform};
use crate::problems::report;
use crate::source::SourceFile;
use bevy_app::{App, Plugin};
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::error::Result;
use bevy_ecs::query::Added;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_ecs::system::{Commands, Query};
use gray_matter::Matter;
use gray_matter::engine::YAML;
use pulldown_cmark::{Options, Parser, html};

/// Parses `.md` files into [`Markdown`], their front matter into [`Data`], and renders [`Html`].
pub struct MarkdownPlugin;

impl Plugin for MarkdownPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Transform,
            (
                parse_markdown
                    .in_set(Produces::<Markdown>::default())
                    .in_set(Produces::<Data>::default()),
                markdown_to_html
                    .in_set(Produces::<Html>::default())
                    .after(Produces::<Markdown>::default()),
            ),
        );
    }
}

/// Markdown without front matter.
#[derive(Component, Clone, Debug, PartialEq, Eq)]
pub struct Markdown(pub String);

fn parse_markdown(
    files: Query<(Entity, &SourceFile), Added<SourceFile>>,
    mut commands: Commands,
) -> Result {
    let mut problems = vec![];
    for (entity, file) in files.iter().filter(|(_, file)| file.has_extension("md")) {
        let parsed = std::fs::read_to_string(&file.path)
            .map_err(|error| error.to_string())
            .and_then(|text| {
                Matter::<YAML>::new()
                    .parse::<serde_json::Value>(&text)
                    .map_err(|error| error.to_string())
            });
        match parsed {
            Ok(parsed) => {
                let mut entity = commands.entity(entity);
                entity.insert(Markdown(parsed.content));
                if let Some(front_matter) = parsed.data {
                    entity.insert(Data(front_matter));
                }
            }
            Err(error) => problems.push(format!("{}: {error}", file.path.display())),
        }
    }
    report(problems)
}

fn markdown_to_html(markdown: Query<(Entity, &Markdown), Added<Markdown>>, mut commands: Commands) {
    for (entity, Markdown(markdown)) in &markdown {
        let mut html = String::new();
        html::push_html(&mut html, Parser::new_ext(markdown, Options::all()));
        commands.entity(entity).insert(Html(html));
    }
}
