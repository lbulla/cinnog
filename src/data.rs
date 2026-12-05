use crate::pipeline::{Produces, Transform};
use crate::problems::report;
use crate::source::SourceFile;
use bevy_app::{App, Plugin};
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::error::Result;
use bevy_ecs::query::{Added, QueryFilter};
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_ecs::system::{Commands, Query};
use serde::de::DeserializeOwned;
use std::any::type_name;
use std::marker::PhantomData;

/// Untyped structured data, e.g. a RON file or markdown front matter.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct Data(pub serde_json::Value);

/// An HTML fragment.
#[derive(Component, Clone, Debug, PartialEq, Eq)]
pub struct Html(pub String);

/// Deserializes [`Data`] into the component `T` on all entities matching the filter `F`.
pub struct Extract<T, F = ()>(PhantomData<fn() -> (T, F)>);

impl<T, F> Default for Extract<T, F> {
    fn default() -> Self {
        Extract(PhantomData)
    }
}

impl<T, F> Plugin for Extract<T, F>
where
    T: Component + DeserializeOwned,
    F: QueryFilter + 'static,
{
    fn build(&self, app: &mut App) {
        app.add_systems(
            Transform,
            extract::<T, F>
                .in_set(Produces::<T>::default())
                .after(Produces::<Data>::default()),
        );
    }
}

#[allow(clippy::type_complexity)]
fn extract<T: Component + DeserializeOwned, F: QueryFilter>(
    data: Query<(Entity, &Data, Option<&SourceFile>), (F, Added<Data>)>,
    mut commands: Commands,
) -> Result {
    let mut problems = vec![];
    for (entity, Data(data), file) in &data {
        match serde_json::from_value::<T>(data.clone()) {
            Ok(value) => {
                commands.entity(entity).insert(value);
            }
            Err(error) => {
                let origin = file.map_or_else(
                    || format!("entity {entity}"),
                    |file| file.path.display().to_string(),
                );
                problems.push(format!(
                    "failed to extract {} from {origin}: {error}",
                    type_name::<T>()
                ));
            }
        }
    }
    report(problems)
}
