use crate::context::{CurrentPage, SharedWorld};
use crate::output::{Contents, OutputDir, OutputPath};
use crate::pipeline::{Produces, Render};
use crate::problems::report;
use crate::serve::ServeAddr;
use any_spawner::Executor;
use bevy_app::{App, Plugin};
use bevy_ecs::component::Component;
use bevy_ecs::entity::Entity;
use bevy_ecs::error::Result;
use bevy_ecs::resource::Resource;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_ecs::world::{EntityRef, World};
use futures::stream::once;
use futures::{FutureExt, StreamExt};
use leptos::config::{LeptosOptions, get_configuration};
use leptos::prelude::*;
use leptos_integration_utils::{BoxedFnOnce, PinnedFuture, PinnedStream, build_response};
use leptos_meta::{ServerMetaContext, provide_meta_context};
use std::any::{Any, type_name};
use std::panic::AssertUnwindSafe;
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
            .insert_resource(ServeAddr(options.site_addr))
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

/// The Leptos view rendered for this entity.
#[derive(Component, Clone)]
pub struct LeptosPage(Arc<ViewOfEntity>);

type ViewOfEntity = dyn Fn(EntityRef) -> Result<PageView, String> + Send + Sync;
type PageView = Box<dyn Fn() -> AnyView + Send + Sync>;

impl LeptosPage {
    /// The parameters of `page` are components of this entity, e.g. a component without props
    /// like `LeptosPage::new(HomePage)`, or
    /// `LeptosPage::new(|meta: PostMeta, html: Html| view! { <BlogPost meta html /> })`.
    pub fn new<Marker>(page: impl PageFn<Marker>) -> Self {
        let page = Arc::new(page);
        LeptosPage(Arc::new(move |entity| page.clone().view(entity)))
    }
}

/// A function returning a view, with up to eight cloneable components as parameters.
pub trait PageFn<Marker>: Send + Sync + 'static {
    /// Clones the parameters from the entity, or names the first missing one.
    fn view(self: Arc<Self>, entity: EntityRef) -> Result<PageView, String>;
}

macro_rules! impl_page_fn {
    ($($param:ident),*) => {
        impl<F, IV, $($param),*> PageFn<fn($($param),*) -> IV> for F
        where
            F: Fn($($param),*) -> IV + Send + Sync + 'static,
            IV: IntoView + 'static,
            $($param: Component + Clone,)*
        {
            #[allow(non_snake_case, unused_variables)]
            fn view(self: Arc<Self>, entity: EntityRef) -> Result<PageView, String> {
                $(
                    let $param = entity
                        .get::<$param>()
                        .ok_or_else(|| type_name::<$param>().to_owned())?
                        .clone();
                )*
                Ok(Box::new(move || self($($param.clone()),*).into_any()))
            }
        }
    };
}

impl_page_fn!();
impl_page_fn!(A);
impl_page_fn!(A, B);
impl_page_fn!(A, B, C);
impl_page_fn!(A, B, C, D);
impl_page_fn!(A, B, C, D, E);
impl_page_fn!(A, B, C, D, E, F1);
impl_page_fn!(A, B, C, D, E, F1, G);
impl_page_fn!(A, B, C, D, E, F1, G, H);

#[derive(Resource, Clone)]
struct LeptosRenderer {
    shell: Shell,
    options: LeptosOptions,
}

fn render_pages(world: &mut World) -> Result {
    let renderer = world.resource::<LeptosRenderer>().clone();
    let routed: Vec<(Entity, OutputPath, LeptosPage)> = world
        .query::<(Entity, &OutputPath, &LeptosPage)>()
        .iter(world)
        .map(|(entity, path, page)| (entity, path.clone(), page.clone()))
        .collect();
    let mut pages = Vec::with_capacity(routed.len());
    let mut missing_data = vec![];
    for (entity, path, page) in routed {
        match (page.0)(world.entity(entity)) {
            Ok(view) => pages.push(Page { entity, path, view }),
            Err(component) => missing_data.push(format!(
                "`{path}` needs `{component}`, which its entity doesn't have"
            )),
        }
    }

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
    for (entity, html) in rendered.pages {
        world.entity_mut(entity).insert(Contents::from(html));
    }
    report(missing_data.into_iter().chain(rendered.problems).collect())
}

struct Rendered {
    pages: Vec<(Entity, String)>,
    problems: Vec<String>,
}

struct Page {
    entity: Entity,
    path: OutputPath,
    view: PageView,
}

fn render_on_new_runtime(
    renderer: &LeptosRenderer,
    pages: Vec<Page>,
    shared: &SharedWorld,
) -> std::io::Result<Rendered> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let _ = Executor::init_tokio();
    let local = tokio::task::LocalSet::new();
    Ok(local.block_on(&runtime, async {
        let mut rendered = Rendered {
            pages: Vec::with_capacity(pages.len()),
            problems: vec![],
        };
        for page in pages {
            let render = render_page(renderer, page.entity, page.view, shared.clone());
            match AssertUnwindSafe(render).catch_unwind().await {
                Ok(html) => rendered.pages.push((page.entity, html)),
                Err(panic) => rendered.problems.push(format!(
                    "rendering `{}` panicked: {}",
                    page.path,
                    panic_message(panic.as_ref())
                )),
            }
        }
        rendered
    }))
}

fn panic_message(panic: &(dyn Any + Send)) -> &str {
    panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown panic")
}

async fn render_page(
    renderer: &LeptosRenderer,
    entity: Entity,
    page: PageView,
    shared: SharedWorld,
) -> String {
    let (meta_context, meta_output) = ServerMetaContext::new();
    let shell = renderer.shell.clone();
    let options = renderer.options.clone();
    let (owner, stream) = build_response(
        // built lazily, so its meta tags are registered after the shell's and take precedence
        move || shell(options, (move || page()).into_any()),
        move || {
            provide_context(meta_context);
            provide_meta_context();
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
