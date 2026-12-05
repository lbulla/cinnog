use crate::datalayer::Datalayer;
use crate::world::DataWorld;
use bevy_ecs::resource::Resource;
use bevy_ecs::system::{IntoSystem, SystemInput};
use leptos::prelude::expect_context;
use std::any::type_name;
use std::sync::{Arc, Mutex};

/// Expect a resource from the data layer.
///
/// Panics when the resource cannot be found. See [`use_resource`] for optional resources.
pub fn expect_resource<R: Resource + Clone>() -> R {
    use_resource::<R>().unwrap_or_else(|| {
        panic!(
            "Expected resource {}, but it didn't exist",
            type_name::<R>()
        )
    })
}

/// Execute a system against the datalayer.
pub fn run_system<S, R, T>(system: S) -> R
where
    S: IntoSystem<(), R, T> + 'static,
    R: 'static,
{
    run_system_with_input(system, ())
}

/// Execute a system with given inputs against the datalayer.
pub fn run_system_with_input<S, I, R, T>(system: S, input: I::Inner<'_>) -> R
where
    S: IntoSystem<I, R, T> + 'static,
    R: 'static,
    I: SystemInput + 'static,
{
    let cinnog = expect_context::<Arc<Mutex<Datalayer>>>();
    let mut data_layer = cinnog.lock().unwrap();

    data_layer.run(system, input)
}

/// Use a resource from the data layer.
pub fn use_resource<R: Resource + Clone>() -> Option<R> {
    let cinnog = expect_context::<Arc<Mutex<Datalayer>>>();
    let lock = cinnog.lock().unwrap();
    lock.get_resource()
}
