use crate::context::{CurrentPage, SharedWorld};
use crate::output::{Contents, OutputDir, OutputPath};
use crate::pipeline::{Produces, Render};
use any_spawner::Executor;
use bevy_app::{App, Plugin};
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::error::Result;
use bevy_ecs::query::With;
use bevy_ecs::resource::Resource;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_ecs::world::World;
use futures::stream::once;
use futures::{FutureExt, StreamExt};
use leptos::config::{LeptosOptions, get_configuration};
use leptos::prelude::*;
use leptos_integration_utils::{BoxedFnOnce, PinnedFuture, PinnedStream, build_response};
use leptos_meta::ServerMetaContext;
use std::sync::{Arc, Mutex, PoisonError};

/// Renders every entity with an [`OutputPath`] and a [`LeptosPage`] to HTML.
///
/// The shell receives the page's view and wraps it into a full document.
pub struct LeptosPlugin {
    shell: Shell,
}

type Shell = Arc<dyn Fn(LeptosOptions, AnyView) -> AnyView + Send + Sync>;

impl LeptosPlugin {
    /// Takes the shell around all pages
    pub fn new<IV: IntoView + 'static>(
        shell: impl Fn(LeptosOptions, AnyView) -> IV + Send + Sync + 'static,
    ) -> Self {
        LeptosPlugin {
            shell: Arc::new(move |options, page| shell(options, page).into_any()),
        }
    }
}

impl Plugin for LeptosPlugin {
    fn build(&self, app: &mut App) {
        let options = get_configuration(None)
            .unwrap_or_else(|error| panic!("failed to load the Leptos configuration: {error}"))
            .leptos_options;
        app.insert_resource(OutputDir(options.site_root.as_ref().into()))
            .insert_resource(LeptosRenderer {
                shell: self.shell.clone(),
                options,
            })
            .add_systems(
                Render,
                render_pages
                    .in_set(Produces::<Contents>::default())
                    // only reads the world and inserts `Contents` on its own pages
                    .ambiguous_with_all(),
            );
    }
}

/// The Leptos component rendered for this entity.
#[derive(Component, Clone)]
pub struct LeptosPage(Arc<dyn Fn() -> AnyView + Send + Sync>);

impl LeptosPage {
    /// Usually a component without props, e.g. `LeptosPage::new(BlogPost)`
    pub fn new<IV: IntoView + 'static>(view: impl Fn() -> IV + Send + Sync + 'static) -> Self {
        LeptosPage(Arc::new(move || view().into_any()))
    }
}

#[derive(Resource, Clone)]
struct LeptosRenderer {
    shell: Shell,
    options: LeptosOptions,
}

fn render_pages(world: &mut World) -> Result {
    let renderer = world.resource::<LeptosRenderer>().clone();
    let pages: Vec<(Entity, LeptosPage)> = world
        .query_filtered::<(Entity, &LeptosPage), With<OutputPath>>()
        .iter(world)
        .map(|(entity, page)| (entity, page.clone()))
        .collect();

    // Components query the world through the Leptos context while it is moved out here.
    let shared: SharedWorld = Arc::new(Mutex::new(Some(std::mem::take(world))));
    let rendered = std::thread::scope(|scope| {
        scope
            .spawn(|| render_on_new_runtime(&renderer, pages, &shared))
            .join()
    });
    *world = shared
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .expect("the world is only taken here");

    let rendered = rendered.map_err(|_| "rendering Leptos pages panicked")??;
    for (entity, html) in rendered {
        world.entity_mut(entity).insert(Contents::from(html));
    }
    Ok(())
}

fn render_on_new_runtime(
    renderer: &LeptosRenderer,
    pages: Vec<(Entity, LeptosPage)>,
    shared: &SharedWorld,
) -> std::io::Result<Vec<(Entity, String)>> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let _ = Executor::init_tokio();
    let local = tokio::task::LocalSet::new();
    Ok(local.block_on(&runtime, async {
        let mut rendered = Vec::with_capacity(pages.len());
        for (entity, page) in pages {
            let html = render_page(renderer, entity, page, shared.clone()).await;
            rendered.push((entity, html));
        }
        rendered
    }))
}

async fn render_page(
    renderer: &LeptosRenderer,
    entity: Entity,
    page: LeptosPage,
    shared: SharedWorld,
) -> String {
    let (meta_context, meta_output) = ServerMetaContext::new();
    let shell = renderer.shell.clone();
    let options = renderer.options.clone();
    let (owner, stream) = build_response(
        move || shell(options, (page.0)()),
        move || {
            provide_context(meta_context);
            provide_context(shared);
            provide_context(CurrentPage(entity));
        },
        stream_in_order,
        false,
    );
    let shared_context = owner
        .shared_context()
        .expect("SSR owner has a shared context");
    let stream = stream.await;
    while let Some(pending) = shared_context.await_deferred() {
        pending.await;
    }
    let html = meta_output
        .inject_meta_context(stream)
        .await
        .collect::<String>()
        .await;
    owner.unset_with_forced_cleanup();
    html
}

fn stream_in_order(
    view: AnyView,
    chunks: BoxedFnOnce<PinnedStream<String>>,
    _supports_out_of_order: bool,
) -> PinnedFuture<PinnedStream<String>> {
    async move {
        let html = view.to_html_stream_in_order().collect::<String>().await;
        Box::pin(once(async move { html }).chain(chunks())) as PinnedStream<String>
    }
    .boxed()
}
