/// Run the first batch on the caller, release other batches in source
/// order, and fall back to local execution if a thread cannot start.
pub(crate) fn ordered<T: Sync, R: Send>(
    items: &[T],
    max: usize,
    cancelled: &impl Fn() -> bool,
    project: impl Fn(&[T]) -> Option<Vec<R>> + Sync,
    mut emit: impl FnMut(R),
) -> Option<()> {
    let max = max.min(items.len());
    let lanes = if max < 2 {
        1
    } else {
        std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1).clamp(1, max))
    };
    if lanes == 1 {
        for result in project(items)? {
            emit(result);
        }
        return Some(());
    }
    let project = &project;
    std::thread::scope(|scope| {
        let mut batches = items.chunks((items.len() + lanes - 1) / lanes);
        let here = batches.next()?;
        let mut tasks = Vec::with_capacity(lanes - 1);
        for batch in batches {
            if cancelled() {
                return None;
            }
            let task = std::thread::Builder::new()
                .name("Kern document".into())
                .spawn_scoped(scope, move || project(batch))
                .ok();
            tasks.push((task, batch));
        }
        for result in project(here)? {
            emit(result);
        }
        for (task, batch) in tasks {
            let group = match task {
                Some(worker) => worker.join().expect("document worker panicked")?,
                None => project(batch)?,
            };
            for result in group {
                emit(result);
            }
        }
        Some(())
    })
}
