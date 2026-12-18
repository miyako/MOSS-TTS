//! numpy-compatible `default_rng(seed)` — SeedSequence + PCG64 — so that the
//! `fixed` sampling mode reproduces the Python oracle bit-for-bit.
//!
//! Ported from numpy v1.26.4 `numpy/random/bit_generator.pyx` (SeedSequence,
//! BSD-3) and `numpy/random/src/pcg64/pcg64.{h,c}` (MIT/Apache-2.0). The unit
//! test validates draws against `numpy.random.default_rng` output.

const INIT_A: u32 = 0x43b0_d7e5;
const MULT_A: u32 = 0x931e_8875;
const INIT_B: u32 = 0x8b51_f9dd;
const MULT_B: u32 = 0x58f3_8ded;
const MIX_MULT_L: u32 = 0xca01_f9dd;
const MIX_MULT_R: u32 = 0x4973_f715;
const XSHIFT: u32 = 16;

fn hashmix(value: u32, hash_const: &mut u32) -> u32 {
    let mut value = value ^ *hash_const;
    *hash_const = hash_const.wrapping_mul(MULT_A);
    value = value.wrapping_mul(*hash_const);
    value ^= value >> XSHIFT;
    value
}

fn mix(x: u32, y: u32) -> u32 {
    let mut result = MIX_MULT_L.wrapping_mul(x).wrapping_sub(MIX_MULT_R.wrapping_mul(y));
    result ^= result >> XSHIFT;
    result
}

/// numpy SeedSequence with a single u64 entropy and default pool_size 4.
struct SeedSequence {
    entropy: [u32; 2],
}

impl SeedSequence {
    fn new(seed: u64) -> Self {
        SeedSequence { entropy: [seed as u32, (seed >> 32) as u32] }
    }

    fn generate_u64_state(&self, words: usize) -> Vec<u64> {
        let mut pool = [0u32; 4];
        let mut hash_const = INIT_A;
        for index in 0..4 {
            let value = if index < self.entropy.len() { self.entropy[index] } else { 0 };
            pool[index] = hashmix(value, &mut hash_const);
        }
        for i_src in 0..4 {
            for i_dst in 0..4 {
                if i_src != i_dst {
                    let mixed = hashmix(pool[i_src], &mut hash_const);
                    pool[i_dst] = mix(pool[i_dst], mixed);
                }
            }
        }
        let mut state = Vec::with_capacity(words);
        let mut hc = INIT_B;
        for index in 0..(words * 2) {
            let mut data_val = pool[index % 4];
            data_val ^= hc;
            hc = hc.wrapping_mul(MULT_B);
            data_val = data_val.wrapping_mul(hc);
            data_val ^= data_val >> XSHIFT;
            state.push(data_val);
        }
        state
            .chunks(2)
            .map(|pair| pair[0] as u64 | ((pair[1] as u64) << 32))
            .collect()
    }
}

/// PCG64 (setseq 128, XSL-RR output) as used by numpy's `Generator`.
pub struct Pcg64 {
    state: u128,
    increment: u128,
}

const PCG_MULTIPLIER: u128 = (2549297995355413924u128 << 64) | 4865540595714422341u128;

impl Pcg64 {
    pub fn new(seed: u64) -> Self {
        let words = SeedSequence::new(seed).generate_u64_state(4);
        let init_state = (words[0] as u128) << 64 | (words[1] as u128);
        let init_seq = (words[2] as u128) << 64 | (words[3] as u128);
        // pcg_setseq_128_srandom_r
        let mut rng = Pcg64 { state: 0, increment: (init_seq << 1) | 1 };
        rng.step();
        rng.state = rng.state.wrapping_add(init_state);
        rng.step();
        rng
    }

    fn step(&mut self) {
        self.state = self.state.wrapping_mul(PCG_MULTIPLIER).wrapping_add(self.increment);
    }

    fn next_u64(&mut self) -> u64 {
        self.step();
        let high = (self.state >> 64) as u64;
        let low = self.state as u64;
        (high ^ low).rotate_right((high >> 58) as u32)
    }

    /// Equivalent of numpy `Generator.random()`: float64 in [0, 1).
    pub fn random(&mut self) -> f64 {
        let value = self.next_u64() >> 11;
        (value as f64) * (1.0 / 9007199254740992.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference() -> serde_json::Value {
        serde_json::json!({
            "0": [0.6369616873214543, 0.2697867137638703, 0.04097352393619469, 0.016527635528529094, 0.8132702392002724, 0.9127555772777217, 0.6066357757671799, 0.7294965609839984, 0.5436249914654229, 0.9350724237877682, 0.8158535541215322, 0.002738500170148095, 0.8574042765875693, 0.033585575305464355, 0.7296554464299441, 0.17565562060255901],
            "42": [0.7739560485559633, 0.4388784397520523, 0.8585979199113825, 0.6973680290593639, 0.09417734788764953, 0.9756223516367559, 0.761139701990353, 0.7860643052769538, 0.12811363267554587, 0.45038593789556713, 0.37079802423258124, 0.9267649888486018, 0.6438651200806645, 0.82276161327083, 0.44341419882733113, 0.2272387217847769],
            "1234": [0.9766997666981422, 0.3801957350196178, 0.9232462337639554, 0.2616924238635442, 0.31909705841419755, 0.11809123296664281, 0.2417662932527851, 0.3185339287822264, 0.9640792451783763, 0.26364980427509377, 0.4410061220535114, 0.6098708094225075, 0.8636212965699608, 0.8637576707745845, 0.674881313349695, 0.6598743479594311],
            "987654321": [0.28459937866143237, 0.17186692398444947, 0.198879542509397, 0.3608632071998167, 0.14729796998020273, 0.2869398971009324, 0.3734106581956158, 0.10167261101543079, 0.19637065333163317, 0.655669209358558],
            "18446744073709551615": [0.6800266789616931, 0.8453117585624743, 0.007403081599260064, 0.8945681264391473, 0.12896523452474162, 0.3188385102672874, 0.5894743473759847, 0.18268758618247305]
        })
    }

    #[test]
    fn matches_numpy_default_rng() {
        let expected = reference();
        for seed in [0u64, 42, 1234, 987654321, 18446744073709551615] {
            let mut rng = Pcg64::new(seed);
            let count = expected[seed.to_string().as_str()].as_array().unwrap().len();
            let values: Vec<f64> = (0..count).map(|_| rng.random()).collect();
            let want: Vec<f64> = expected[seed.to_string().as_str()]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap())
                .collect();
            for (index, (got, want)) in values.iter().zip(want.iter()).enumerate() {
                assert!(
                    (got - want).abs() < 1e-15,
                    "seed {seed} sample {index}: got {got}, want {want}"
                );
            }
        }
    }
}
