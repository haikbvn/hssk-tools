use std::future::Future;
use std::sync::Arc;

use gpui_kit::{Context, Window};

/// Run a Tokio future on GPUI's background executor and deliver its result to `on_done`
/// on the foreground UI thread (`Context<V>`).
pub fn spawn_tokio_once<V, T, Fut, F>(
    rt: Arc<tokio::runtime::Runtime>,
    cx: &mut Context<V>,
    fut: Fut,
    on_done: F,
) where
    V: 'static,
    T: Send + 'static,
    Fut: Future<Output = T> + Send + 'static,
    F: FnOnce(&mut V, T, &mut Context<V>) + 'static,
{
    cx.spawn(async move |this, cx| {
        let out = cx
            .background_executor()
            .spawn(async move { rt.block_on(fut) })
            .await;
        let _ = this.update(cx, |view, cx| {
            on_done(view, out, cx);
        });
    })
    .detach();
}

/// Run a Tokio future on GPUI's background executor and deliver its result to `on_done`
/// with both `&mut Window` and `&mut Context<V>` on the foreground UI thread.
pub fn spawn_tokio_once_in<V, T, Fut, F>(
    rt: Arc<tokio::runtime::Runtime>,
    window: &Window,
    cx: &mut Context<V>,
    fut: Fut,
    on_done: F,
) where
    V: 'static,
    T: Send + 'static,
    Fut: Future<Output = T> + Send + 'static,
    F: FnOnce(&mut V, T, &mut Window, &mut Context<V>) + 'static,
{
    cx.spawn_in(window, async move |this, cx| {
        let out = cx
            .background_executor()
            .spawn(async move { rt.block_on(fut) })
            .await;
        let _ = cx.update(|window, app| {
            let _ = this.update(app, |view, cx| {
                on_done(view, out, window, cx);
            });
        });
    })
    .detach();
}
