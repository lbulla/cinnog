use bevy_ecs::entity::Entity;
use bevy_ecs::resource::Resource;
use bevy_ecs::system::{IntoSystem, SystemInput};
use bevy_ecs::world::World;
use leptos::prelude::expect_context;
use std::any::type_name;
use std::sync::{Arc, Mutex};

/// `None` outside of rendering
pub(crate) type SharedWorld = Arc<Mutex<Option<World>>>;

#[derive(Clone, Copy)]
pub(crate) struct CurrentPage(pub Entity);

fn with_world<T>(f: impl FnOnce(&mut World) -> T) -> T {
    let world = expect_context::<SharedWorld>();
    let mut world = world
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    f(world
        .as_mut()
        .expect("the data layer is only available while rendering"))
}

/// The entity of the page being rendered.
pub fn use_page() -> Entity {
    expect_context::<CurrentPage>().0
}

/// Panics if the resource does not exist. See [`use_resource`].
pub fn expect_resource<R: Resource + Clone>() -> R {
    use_resource::<R>().unwrap_or_else(|| {
        panic!(
            "expected resource {}, but it didn't exist",
            type_name::<R>()
        )
    })
}

/// A clone of a resource from the data layer.
pub fn use_resource<R: Resource + Clone>() -> Option<R> {
    with_world(|world| world.get_resource::<R>().cloned())
}

/// Run a system against the data layer.
pub fn run_system<S, R, T>(system: S) -> R
where
    S: IntoSystem<(), R, T> + 'static,
    R: 'static,
{
    run_system_with_input(system, ())
}

/// Run a system with input against the data layer.
pub fn run_system_with_input<S, I, R, T>(system: S, input: I::Inner<'_>) -> R
where
    S: IntoSystem<I, R, T> + 'static,
    R: 'static,
    I: SystemInput + 'static,
{
    with_world(|world| {
        world
            .run_system_cached_with(system, input)
            .unwrap_or_else(|error| panic!("failed to run system: {error}"))
    })
}
