use luna_ecs::{Entity, component};

component! {
    /// A xoshiro128** generator. The `luna.logic` singleton holds one (seed 0 unless the game
    /// writes another); entities may hold their own, from [`Rng::for_entity`].
    pub struct Rng {
        pub state: [u32; 4],
    }
    flags: ROLLBACK
}

fn splitmix64(x: &mut u64) -> u64 {
    *x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *x;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

impl Rng {
    /// The state is two splitmix64 outputs of `seed`, low half first.
    pub fn seeded(seed: u64) -> Rng {
        let mut x = seed;
        let (a, b) = (splitmix64(&mut x), splitmix64(&mut x));
        let mut state = [a as u32, (a >> 32) as u32, b as u32, (b >> 32) as u32];
        if state == [0; 4] {
            state[0] = 1; // the all-zero state never leaves zero
        }
        Rng { state }
    }

    /// A generator of its own for `entity`, from the game's `seed` and the entity's bits.
    pub fn for_entity(seed: u64, entity: Entity) -> Rng {
        Rng::seeded(seed ^ entity.to_bits().wrapping_mul(0x9e37_79b9_7f4a_7c15))
    }

    pub fn next_u32(&mut self) -> u32 {
        let s = &mut self.state;
        let out = s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = s[1] << 9;
        s[2] ^= s[0];
        s[3] ^= s[1];
        s[1] ^= s[2];
        s[0] ^= s[3];
        s[2] ^= t;
        s[3] = s[3].rotate_left(11);
        out
    }

    /// Uniform in `[0, 1)`.
    pub fn next_f32(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 / (1u32 << 24) as f32
    }

    /// In `0..n` (0 for `n` = 0), by multiply and shift: biased by at most `n / 2^32`.
    pub fn below(&mut self, n: u32) -> u32 {
        ((self.next_u32() as u64 * n as u64) >> 32) as u32
    }
}
