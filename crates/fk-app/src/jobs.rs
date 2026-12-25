//! Работа в фоне: поток, результат которого окно забирает, когда он готов.
use eframe::egui::Context;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, TryRecvError};
use std::time::Duration;

pub use fk_model::making::Course;

pub struct Job<T>(Receiver<T>);

pub enum Poll<T> {
    Ready(T),
    Wait,
    /// Поток упал: подробности в crash.log.
    Dead,
}

impl<T: Send + 'static> Job<T> {
    pub fn spawn(ctx: &Option<Context>, f: impl FnOnce() -> T + Send + 'static) -> Job<T> {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            // Окно разбудим и тогда, когда поток упадёт: иначе ожидание не закончится до движения мыши.
            struct Wake(Option<Context>);
            impl Drop for Wake {
                fn drop(&mut self) {
                    if let Some(c) = &self.0 {
                        c.request_repaint();
                    }
                }
            }
            let _wake = Wake(ctx);
            let _ = tx.send(f());
            drop(tx);
        });
        Job(rx)
    }
    pub fn poll(&self) -> Poll<T> {
        match self.0.try_recv() {
            Ok(v) => Poll::Ready(v),
            Err(TryRecvError::Empty) => Poll::Wait,
            Err(TryRecvError::Disconnected) => Poll::Dead,
        }
    }
    /// Подождать совсем немного: быстрый ответ лучше показать в этом же кадре.
    pub fn wait(&self, d: Duration) -> Poll<T> {
        match self.0.recv_timeout(d) {
            Ok(v) => Poll::Ready(v),
            Err(RecvTimeoutError::Timeout) => Poll::Wait,
            Err(RecvTimeoutError::Disconnected) => Poll::Dead,
        }
    }
}
