//! Typed desktop queries share the policy worker's validation and rollback path.
use fractal_core::{Layout, desktop::Query};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap};

#[derive(Default)]
struct Cache {
    generation: u64,
    values: HashMap<(&'static str, Vec<u8>), Value>,
}
thread_local! { static CACHE: RefCell<Cache> = RefCell::new(Cache::default()); }

/// Cache identical pure queries within one frame, invalidating on every worker
/// promotion or rollback. Live state is never cached inside the disposable worker.
pub(crate) fn begin_frame() {
    CACHE.with_borrow_mut(|cache| cache.values.clear());
}

pub(crate) fn query<Q: Query>(query: Q) -> Q::Output {
    if !super::runtime::enabled() {
        return query.run();
    }
    let key = (
        Q::METHOD,
        serde_json::to_vec(&query).expect("desktop query must be serializable"),
    );
    let cached = CACHE.with_borrow_mut(|cache| {
        if cache.generation != super::runtime::generation() {
            cache.values.clear();
        }
        cache.values.get(&key).cloned()
    });
    if let Some(result) = cached {
        return serde_json::from_value(result).expect("validated desktop cache");
    }
    let layout = Layout::default();
    let result = super::runtime::evaluate(
        &layout,
        "desktop",
        vec![json!(Q::METHOD), json!(query)],
        &layout,
        |value| {
            let result = serde_json::from_value(value.clone()).ok()?;
            query.accepts(&result).then_some(result)
        },
    )
    .map(|(_, result)| result)
    .unwrap_or_else(|| query.run());
    CACHE.with_borrow_mut(|cache| {
        let generation = super::runtime::generation();
        if cache.generation != generation || cache.values.len() >= 512 {
            cache.values.clear();
        }
        cache.generation = generation;
        cache.values.insert(key, json!(result));
    });
    result
}
