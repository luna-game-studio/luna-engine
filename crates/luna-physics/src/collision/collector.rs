//! Collectors receive query hits and steer early out.

/// A query result. Its kind fixes how "better" hits are ordered (smaller early-out fraction wins).
pub trait CollisionResult: Clone {
    /// Early-out fraction of a fresh collector (accepts every hit).
    const INITIAL_EARLY_OUT_FRACTION: f32;
    /// At or below this fraction the collector wants no more hits.
    const SHOULD_EARLY_OUT_FRACTION: f32;
    /// Ordering key of this hit; smaller is better.
    fn early_out_fraction(&self) -> f32;
}

/// Receives hits from a query. Queries skip work that cannot beat `early_out_fraction`.
pub trait CollisionCollector<R: CollisionResult> {
    /// Called for every hit found.
    fn add_hit(&mut self, hit: &R);

    /// Hits must be better than this to be of interest.
    fn early_out_fraction(&self) -> f32;

    /// Sets the early-out fraction to any value.
    fn reset_early_out_fraction(&mut self, fraction: f32);

    /// Lowers the early-out fraction (must not raise it).
    fn update_early_out_fraction(&mut self, fraction: f32) {
        debug_assert!(fraction <= self.early_out_fraction());
        self.reset_early_out_fraction(fraction);
    }

    /// Asks the query to stop as soon as possible.
    fn force_early_out(&mut self) {
        self.reset_early_out_fraction(R::SHOULD_EARLY_OUT_FRACTION);
    }

    /// True when the collector accepts no further hits.
    fn should_early_out(&self) -> bool {
        self.early_out_fraction() <= R::SHOULD_EARLY_OUT_FRACTION
    }

    /// Early-out fraction clamped above zero (casts use negative values for penetration).
    fn positive_early_out_fraction(&self) -> f32 {
        self.early_out_fraction().max(f32::MIN_POSITIVE)
    }
}

/// Collects every hit.
#[derive(Clone, Debug)]
pub struct AllHitCollector<R: CollisionResult> {
    pub hits: Vec<R>,
    early_out: f32,
}

impl<R: CollisionResult> Default for AllHitCollector<R> {
    fn default() -> Self {
        Self {
            hits: Vec::new(),
            early_out: R::INITIAL_EARLY_OUT_FRACTION,
        }
    }
}

impl<R: CollisionResult> AllHitCollector<R> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears the hits so the collector can be reused (keeps the capacity).
    pub fn reset(&mut self) {
        self.hits.clear();
        self.early_out = R::INITIAL_EARLY_OUT_FRACTION;
    }

    /// Orders hits best first.
    pub fn sort(&mut self) {
        self.hits
            .sort_by(|a, b| a.early_out_fraction().total_cmp(&b.early_out_fraction()));
    }

    pub fn had_hit(&self) -> bool {
        !self.hits.is_empty()
    }
}

impl<R: CollisionResult> CollisionCollector<R> for AllHitCollector<R> {
    fn add_hit(&mut self, hit: &R) {
        self.hits.push(hit.clone());
    }
    fn early_out_fraction(&self) -> f32 {
        self.early_out
    }
    fn reset_early_out_fraction(&mut self, fraction: f32) {
        self.early_out = fraction;
    }
}

/// Keeps only the best hit and lowers the early-out fraction to it.
#[derive(Clone, Debug)]
pub struct ClosestHitCollector<R: CollisionResult> {
    pub hit: Option<R>,
    early_out: f32,
}

impl<R: CollisionResult> Default for ClosestHitCollector<R> {
    fn default() -> Self {
        Self {
            hit: None,
            early_out: R::INITIAL_EARLY_OUT_FRACTION,
        }
    }
}

impl<R: CollisionResult> ClosestHitCollector<R> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn had_hit(&self) -> bool {
        self.hit.is_some()
    }
}

impl<R: CollisionResult> CollisionCollector<R> for ClosestHitCollector<R> {
    fn add_hit(&mut self, hit: &R) {
        let f = hit.early_out_fraction();
        if self.hit.as_ref().is_none_or(|h| f < h.early_out_fraction()) {
            self.update_early_out_fraction(f);
            self.hit = Some(hit.clone());
        }
    }
    fn early_out_fraction(&self) -> f32 {
        self.early_out
    }
    fn reset_early_out_fraction(&mut self, fraction: f32) {
        self.early_out = fraction;
    }
}

/// Stops the query at the first hit.
#[derive(Clone, Debug)]
pub struct AnyHitCollector<R: CollisionResult> {
    pub hit: Option<R>,
    early_out: f32,
}

impl<R: CollisionResult> Default for AnyHitCollector<R> {
    fn default() -> Self {
        Self {
            hit: None,
            early_out: R::INITIAL_EARLY_OUT_FRACTION,
        }
    }
}

impl<R: CollisionResult> AnyHitCollector<R> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn had_hit(&self) -> bool {
        self.hit.is_some()
    }
}

impl<R: CollisionResult> CollisionCollector<R> for AnyHitCollector<R> {
    fn add_hit(&mut self, hit: &R) {
        debug_assert!(self.hit.is_none(), "hit added after forcing early out");
        self.force_early_out();
        self.hit = Some(hit.clone());
    }
    fn early_out_fraction(&self) -> f32 {
        self.early_out
    }
    fn reset_early_out_fraction(&mut self, fraction: f32) {
        self.early_out = fraction;
    }
}
