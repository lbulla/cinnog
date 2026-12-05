use crate::data::Data;
use crate::pipeline::{Produces, Transform};
use crate::problems::report;
use crate::source::SourceFile;
use bevy_app::{App, Plugin};
use bevy_ecs::entity::Entity;
use bevy_ecs::error::Result;
use bevy_ecs::query::Added;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_ecs::system::{Commands, Query};

/// Parses `.ron` files into [`Data`].
pub struct RonPlugin;

impl Plugin for RonPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Transform, parse_ron.in_set(Produces::<Data>::default()));
    }
}

fn parse_ron(
    files: Query<(Entity, &SourceFile), Added<SourceFile>>,
    mut commands: Commands,
) -> Result {
    let mut problems = vec![];
    for (entity, file) in files.iter().filter(|(_, file)| file.has_extension("ron")) {
        let parsed = std::fs::read_to_string(&file.path)
            .map_err(|error| error.to_string())
            .and_then(|text| {
                ron::from_str::<serde_json::Value>(&text).map_err(|error| error.to_string())
            });
        match parsed {
            Ok(data) => {
                commands.entity(entity).insert(Data(data));
            }
            Err(error) => problems.push(format!("{}: {error}", file.path.display())),
        }
    }
    report(problems)
}
