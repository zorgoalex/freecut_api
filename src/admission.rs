//! Keep one HTTP admission slot for the full lifetime of a solve, even
//! when the client goes away in the middle of a blocking calculation.
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::sync::OwnedSemaphorePermit;
use tokio::task::{JoinError, JoinHandle};

struct Request {
    _permit: OwnedSemaphorePermit,
    stop: Arc<AtomicBool>,
}

tokio::task_local! {
    static CURRENT: Arc<Request>;
}

// Only the owning future signals cancellation. A finished blocking stage
// drops one reference to the shared slot, never the whole request.
struct OnExit(Arc<AtomicBool>);
impl Drop for OnExit {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

pub(crate) async fn run<T>(permit: OwnedSemaphorePermit, work: impl Future<Output = T>) -> T {
    let stop = Arc::new(AtomicBool::new(false));
    let _on_exit = OnExit(Arc::clone(&stop));
    let request = Arc::new(Request {
        _permit: permit,
        stop,
    });
    CURRENT.scope(request, work).await
}

pub(crate) fn signal() -> Option<Arc<AtomicBool>> {
    CURRENT.try_with(|r| Arc::clone(&r.stop)).ok()
}

pub(crate) fn cancelled() -> bool {
    CURRENT
        .try_with(|r| r.stop.load(Ordering::Relaxed))
        .unwrap_or(false)
}

pub(crate) fn spawn<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> JoinHandle<T> {
    let request = CURRENT.try_with(Arc::clone).ok();
    tokio::task::spawn_blocking(move || match request {
        Some(request) => CURRENT.sync_scope(request, work),
        // The solver can also be used from tests or standalone tools.
        None => work(),
    })
}

// Drop a queued task before it starts. An already-running task
// observes the signal and keeps the slot until it actually returns.
pub(crate) struct AbortOnDrop(pub(crate) tokio::task::AbortHandle);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, JoinError> {
    let task = spawn(work);
    let _abort = AbortOnDrop(task.abort_handle());
    task.await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::sync::{oneshot, Semaphore};

    #[tokio::test]
    async fn cancellation_keeps_the_permit_until_the_worker_finishes() {
        let slots = Arc::new(Semaphore::new(1));
        let permit = slots.clone().acquire_owned().await.unwrap();
        let (ready, started) = oneshot::channel();
        let (saw_stop, stopped) = oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let request = tokio::spawn(run(permit, async move {
            blocking(move || {
                assert!(!cancelled());
                let stop = signal().unwrap();
                ready.send(()).unwrap();
                let start = std::time::Instant::now();
                while !cancelled() {
                    assert!(start.elapsed() < Duration::from_secs(5));
                    std::thread::sleep(Duration::from_millis(1));
                }
                assert!(stop.load(Ordering::Relaxed));
                saw_stop.send(()).unwrap();
                wait.recv_timeout(Duration::from_secs(5)).unwrap();
            })
            .await
            .unwrap();
        }));
        started.await.unwrap();
        request.abort();
        assert!(request.await.unwrap_err().is_cancelled());
        tokio::time::timeout(Duration::from_secs(5), stopped)
            .await
            .unwrap()
            .unwrap();
        assert!(slots.clone().try_acquire_owned().is_err());
        assert!(!cancelled());
        release.send(()).unwrap();
        let second = tokio::time::timeout(Duration::from_secs(5), slots.clone().acquire_owned())
            .await
            .unwrap()
            .unwrap();
        run(second, async {
            assert!(!cancelled());
            assert!(blocking(|| !cancelled()).await.unwrap());
            assert_eq!(slots.available_permits(), 0);
        })
        .await;
        assert_eq!(slots.available_permits(), 1);
    }
}
