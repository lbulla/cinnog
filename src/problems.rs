use bevy_ecs::error::Result;

pub(crate) fn report(problems: Vec<String>) -> Result {
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n").into())
    }
}
