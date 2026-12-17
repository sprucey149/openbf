//! The sim's transcendental functions, on one implementation everywhere.
//!
//! `f32::sin_cos`/`atan2`/`asin` in `std` call the *host* libm — glibc here,
//! a different one on Windows, macOS or wasm — and those libms disagree in
//! the last bits. A replay is a bit-exact contract (PLAN §Determinism), so a
//! log recorded on one box has to reproduce on every other one; routing the
//! sim's transcendentals through the `libm` crate (a pure-Rust port of MUSL's
//! libm, no platform code) is what makes that true. `core::fmath` is the
//! single door.
//!
//! What deliberately stays on `std`:
//! - `sqrt`: IEEE-754 requires it to be correctly rounded, so every platform
//!   already agrees bit-for-bit, and `f32::sqrt` is one hardware instruction.
//!   That covers glam's `length`/`normalize`/`distance` too — sqrt-only.
//! - `%`, `abs`, `clamp`, `to_radians` and plain `+ - * /`: each is exact or
//!   a single correctly-rounded operation, pinned by IEEE-754 itself.
//!   `f32::clamp` is two comparisons and two selects, so a signed zero or a
//!   NaN comes out the same on every CPU (measured, below). glam's vector
//!   `min`/`max`/`clamp`/`clamp_length*` under `scalar-math` are comparisons
//!   too and also stay.
//!
//! What does NOT stay on `std`: `f32::max`/`min` (and `f64`'s). LLVM lowers
//! them per CPU, and the CPUs disagree on a tie between `+0.0` and `-0.0` and
//! on which NaN comes back: x86's `maxss` returns the second operand on a tie,
//! AArch64's `fmaxnm` orders `-0.0` below `+0.0`. A weapon's spread decays
//! with `(spread - dt * rate).max(floor)`; on x86 that is `-0.0`, on Apple
//! Silicon `+0.0`, and the state hashes part within seconds
//! (analysis/plan/LAN_MULTIPLAYER.md §7). [`max`]/[`min`] and
//! [`FloatExt::fmax`]/[`FloatExt::fmin`] are the same choice written as plain
//! comparisons, giving bit-for-bit what x86 gives today, so no x86 hash moves.
//! Clippy refuses `f32::max`/`min` in `core` and `game` (`clippy.toml`).
//!
//! The rule is enforced, not just documented: `no_std_transcendentals_in_core`
//! in fmath/tests.rs re-reads `core/src` and fails if any file other than
//! this one calls a transcendental method, primitive path/function value or
//! denied glam helper outside `#[cfg(test)]`, and
//! `no_std_transcendentals_in_game_sim_inputs` does the same over `game/src`,
//! where the load path builds sim inputs, all but its presentation files
//! and the exact, counted drawing expressions in mixed files.
//! `no_wall_clock_in_core` walks the same files for `Instant`, `SystemTime`
//! and `std::time`, allowing only two diagnostic timers.
//!
//! glam's vector code is the other half of the same contract: its default
//! SIMD paths add lanes in a different order on SSE2 and NEON, so the
//! workspace builds glam with `scalar-math` (engine/Cargo.toml,
//! analysis/plan/LAN_MULTIPLAYER.md §7). The assertion below refuses to
//! compile `core` without it: only the scalar `Quat` and `Vec4` drop the
//! 16-byte alignment their SIMD registers need.

/// Sine and cosine of `x` radians together, as `(sin, cos)`.
#[inline]
pub fn sin_cos(x: f32) -> (f32, f32) {
    (libm::sinf(x), libm::cosf(x))
}

/// The angle in radians of the vector `(x, y)`, in `[-pi, pi]`.
#[inline]
pub fn atan2(y: f32, x: f32) -> f32 {
    libm::atan2f(y, x)
}

/// Arcsine of `x` in radians. NaN outside `[-1, 1]` — clamp before calling.
#[inline]
pub fn asin(x: f32) -> f32 {
    libm::asinf(x)
}

/// e^x.
#[inline]
pub fn exp(x: f32) -> f32 {
    libm::expf(x)
}

#[inline]
pub fn powf(x: f32, y: f32) -> f32 {
    libm::powf(x, y)
}

/// Square a scalar with one deterministic multiplication.
#[inline]
pub fn square(x: f32) -> f32 {
    x * x
}

/// Larger of `a` and `b`, as x86-64 computes `f32::max` (`maxss` with NaN
/// handling), on every CPU: `a` when `a > b` or `b` is NaN, otherwise `b`.
/// So a tie (`+0.0` vs `-0.0`) gives `b`, a NaN operand gives the other one,
/// and two NaNs give `a`, its payload untouched. Measured on x86-64 against
/// `f32::max` in debug and release over every pair of signed zeros,
/// infinities, subnormals, extremes and NaN payloads (fmath tests).
#[inline]
pub fn max<F: FloatExt>(a: F, b: F) -> F {
    a.fmax(b)
}

/// Smaller of `a` and `b`, as x86-64 computes `f32::min`: `a` when `a < b`
/// or `b` is NaN, otherwise `b` (see [`max`]).
#[inline]
pub fn min<F: FloatExt>(a: F, b: F) -> F {
    a.fmin(b)
}

/// The NaN every hash feeds for any NaN: `f32::NAN`, so a NaN constant the
/// sim stores as a sentinel (a hover's missing leg, `Vec3::NAN`) hashes
/// exactly as before. A NaN made at run time is `0xffc0_0000` on x86 and
/// `0x7fc0_0000` on AArch64, so hashing raw bits would part the two over a
/// NaN both computed the same way.
pub const HASH_NAN_BITS: u32 = 0x7fc0_0000;

/// [`HASH_NAN_BITS`] for an `f64` (`f64::NAN`).
pub const HASH_NAN_BITS_F64: u64 = 0x7ff8_0000_0000_0000;

/// The sim's float operations that must not differ between CPUs, as methods
/// so a call site keeps its shape: `x.max(y)` becomes `x.fmax(y)`.
pub trait FloatExt: Copy {
    /// The float's bit pattern type.
    type Bits;
    /// [`max`]: x86's `f32::max` on every CPU.
    fn fmax(self, other: Self) -> Self;
    /// [`min`]: x86's `f32::min` on every CPU.
    fn fmin(self, other: Self) -> Self;
    /// `to_bits` for a hash or digest: any NaN as [`HASH_NAN_BITS`].
    fn hash_bits(self) -> Self::Bits;
}

macro_rules! float_ext {
    ($f:ty, $bits:ty, $nan:expr) => {
        impl FloatExt for $f {
            type Bits = $bits;
            #[inline]
            fn fmax(self, other: $f) -> $f {
                if self > other || other.is_nan() {
                    self
                } else {
                    other
                }
            }
            #[inline]
            fn fmin(self, other: $f) -> $f {
                if self < other || other.is_nan() {
                    self
                } else {
                    other
                }
            }
            #[inline]
            fn hash_bits(self) -> $bits {
                if self.is_nan() {
                    $nan
                } else {
                    self.to_bits()
                }
            }
        }
    };
}
float_ext!(f32, u32, HASH_NAN_BITS);
float_ext!(f64, u64, HASH_NAN_BITS_F64);

/// glam is built with `scalar-math`: every CPU runs the sim's vector maths
/// as the same plain f32 operations in the same order. Under the SIMD paths
/// (SSE2, NEON, wasm simd128, core-simd) `Quat` and `Vec4` are 16-byte
/// aligned; only the scalar types are aligned like an `f32`.
pub const GLAM_SCALAR_MATH: bool = std::mem::align_of::<glam::Quat>() == 4
    && std::mem::align_of::<glam::Vec4>() == 4
    && std::mem::align_of::<glam::Mat4>() == 4;

const _: () = assert!(
    GLAM_SCALAR_MATH,
    "glam must be built with its `scalar-math` feature (engine/Cargo.toml): its SIMD paths \
     round differently on x86 and ARM and LAN players desync (analysis/plan/LAN_MULTIPLAYER.md §7)"
);

#[cfg(test)]
mod tests;
