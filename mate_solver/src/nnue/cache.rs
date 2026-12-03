use std::sync::Mutex;

use crate::{features::FeatureRole, tt::Tt};

// Cache contents are derived state, excluded from scorer equality and cloning.
// Each scorer owns its cache, so model changes cannot reuse stale scores.
pub(super) struct ScoreCache {
    size: usize,
    table: Mutex<Option<Tt<(FeatureRole, i32)>>>,
}

impl ScoreCache {
    pub(super) fn new(size: usize) -> Self {
        assert!(size == 0 || (size >= 2 && size.is_power_of_two()));
        Self {
            size,
            table: Mutex::new(None),
        }
    }

    pub(super) fn clear(&self) {
        if let Some(table) = self.table.lock().unwrap().as_mut() {
            table.clear();
        }
    }

    pub(super) fn score(&self, key: u64, role: FeatureRole, compute: impl FnOnce() -> i32) -> i32 {
        if self.size == 0 {
            return compute();
        }
        let mut guard = self.table.lock().unwrap();
        let table = guard.get_or_insert_with(|| Tt::new(self.size));
        if let Some((cached_role, score)) = table.fetch(key) {
            if cached_role == role {
                return score;
            }
        }
        let score = compute();
        table.insert(key, (role, score));
        score
    }
}

impl Clone for ScoreCache {
    fn clone(&self) -> Self {
        Self::new(self.size)
    }
}

impl std::fmt::Debug for ScoreCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScoreCache")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl PartialEq for ScoreCache {
    fn eq(&self, other: &Self) -> bool {
        self.size == other.size
    }
}
impl Eq for ScoreCache {}

#[cfg(test)]
mod tests {
    use super::*;
    use FeatureRole::{Attacker, Defender};

    #[test]
    fn hits_roles_clear_and_clone_do_not_reuse_inapplicable_scores() {
        let cache = ScoreCache::new(2);
        assert_eq!(cache.score(7, Attacker, || 11), 11);
        assert_eq!(cache.score(7, Attacker, || panic!("cache miss")), 11);
        assert_eq!(cache.score(7, Defender, || 22), 22);
        assert_eq!(cache.score(7, Attacker, || 33), 33);
        let cloned = cache.clone();
        assert_eq!(cloned.score(7, Attacker, || 44), 44);
        cache.clear();
        assert_eq!(cache.score(7, Attacker, || 55), 55);
    }

    #[test]
    fn replacement_and_disabled_cache_recompute_scores() {
        let cache = ScoreCache::new(2);
        for key in [0, 2, 4, 6, 8] {
            assert_eq!(cache.score(key, Attacker, || key as i32), key as i32);
        }
        assert_eq!(cache.score(6, Attacker, || 60), 60);
        assert_eq!(
            cache.score(0, Attacker, || panic!("unrelated entry lost")),
            0
        );
        let disabled = ScoreCache::new(0);
        assert_eq!(disabled.score(0, Attacker, || 1), 1);
        assert_eq!(disabled.score(0, Attacker, || 2), 2);
    }
}
