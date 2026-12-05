use crate::output::{OutputDir, WriteToDisk, write_outputs};
use bevy_app::{App, MainScheduleOrder, Plugin, Update};
use bevy_ecs::component::Component;
use bevy_ecs::schedule::{
    InternedScheduleLabel, IntoScheduleConfigs, LogLevel, ScheduleBuildSettings, ScheduleLabel,
    SystemSet,
};
use core::fmt;
use core::hash::{Hash, Hasher};
use core::marker::PhantomData;

/// Bring raw data into the world, e.g. from files or APIs.
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Source;

/// Turn raw data into the components the site works with.
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Transform;

/// Decide which files the site consists of by inserting [`OutputPath`](crate::OutputPath)s.
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Route;

/// Produce the [`Contents`](crate::Contents) of every output.
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Render;

/// Write all outputs to the [`OutputDir`].
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
pub struct Emit;

fn phases() -> [InternedScheduleLabel; 5] {
    [
        Source.intern(),
        Transform.intern(),
        Route.intern(),
        Render.intern(),
        Emit.intern(),
    ]
}

/// System set for systems that insert `T`.
///
/// Order against data instead of plugins: a system reading `T` runs
/// `.after(Produces::<T>::default())`, whichever plugin produces `T`.
pub struct Produces<T: Component>(PhantomData<fn() -> T>);

impl<T: Component> SystemSet for Produces<T> {
    fn dyn_clone(&self) -> Box<dyn SystemSet> {
        Box::new(Self::default())
    }
}

impl<T: Component> Default for Produces<T> {
    fn default() -> Self {
        Self(PhantomData)
    }
}

impl<T: Component> Clone for Produces<T> {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl<T: Component> fmt::Debug for Produces<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Produces<{}>", core::any::type_name::<T>())
    }
}

impl<T: Component> PartialEq for Produces<T> {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl<T: Component> Eq for Produces<T> {}

impl<T: Component> Hash for Produces<T> {
    fn hash<H: Hasher>(&self, _state: &mut H) {}
}

/// Runs the phases right after [`Update`] and writes all outputs in [`Emit`].
pub struct CinnogPlugin;

impl Plugin for CinnogPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<OutputDir>();

        // `insert_after` compares concrete label types, so interned labels from `phases()` don't work
        let mut order = app.world_mut().resource_mut::<MainScheduleOrder>();
        order.insert_after(Update, Source);
        order.insert_after(Source, Transform);
        order.insert_after(Transform, Route);
        order.insert_after(Route, Render);
        order.insert_after(Render, Emit);

        for phase in phases() {
            app.edit_schedule(phase, |schedule| {
                schedule.set_build_settings(ScheduleBuildSettings {
                    ambiguity_detection: LogLevel::Warn,
                    ..Default::default()
                });
            });
        }

        app.add_systems(Emit, write_outputs.in_set(WriteToDisk));
    }
}
