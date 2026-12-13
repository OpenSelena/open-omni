
use std::future::Future;
use std::sync::Arc;
use tokio::sync::Semaphore;
pub async fn async_pool<T, R, F, Fut>(concurrency: usize, items: Vec<T>, worker: F) -> Vec<R>
where T: Clone + Send + 'static, R: Send + 'static, F: Fn(T) -> Fut + Clone + Send + Sync + 'static, Fut: Future<Output = R> + Send + 'static,
{
    if items.is_empty() { return vec![]; }
    let sem = Arc::new(Semaphore::new(std::cmp::max(1, concurrency)));
    let worker = Arc::new(worker);
    let mut handles = Vec::with_capacity(items.len());
    for item in items {
        let sem = sem.clone(); let worker = worker.clone();
        handles.push(tokio::spawn(async move { let _permit = sem.acquire().await.unwrap(); worker(item).await }));
    }
    let mut results = Vec::with_capacity(handles.len());
    for h in handles { results.push(h.await.unwrap_or_else(|_| panic!("pool worker panicked"))); }
    results
}
