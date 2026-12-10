//! # aphyn_math
//!
//! Linear-algebra and numeric primitives the engine builds on: vectors,
//! matrices, quaternions, color parsing, and interpolation helpers.
//!
//! # How to use
//!
//! Every type here is generic over the element type. The numeric operations are
//! available for the built-in scalar types ([`f32`], [`f64`], the integer types,
//! and so on) through the [`Number`] and [`Primitive`] traits.
//!
//! #### Vector arithmetic
//!
//! [`Vec2`], [`Vec3`], and [`Vec4`] support the usual operators plus geometric
//! operations such as [`dot`](Vec3::dot), [`cross`](Vec3::cross),
//! [`length`](Vec3::length), and [`normalized`](Vec3::normalized).
//!
//! ```
//! use aphyn_math::Vec3;
//!
//! let a = Vec3::new(1.0, 2.0, 3.0);
//! let b = Vec3::new(4.0, 5.0, 6.0);
//!
//! let sum = a + b;
//! let dot = a.dot(b);
//! let cross = a.cross(b);
//! let unit = a.normalized();
//! let len = a.length(); // always f64
//!
//! assert_eq!(sum, Vec3::new(5.0, 7.0, 9.0));
//! assert_eq!(dot, 32.0);
//! ```
//!
//! #### Swizzling
//!
//! Vectors expose generated accessors that reorder or resize their components,
//! Unity/GLSL style. The name lists the components to read; an `n` in the name
//! marks a slot filled by an extra argument instead of an existing component.
//!
//! ```
//! use aphyn_math::{Vec2, Vec3};
//!
//! let v = Vec3::new(1.0, 2.0, 3.0);
//!
//! let xy: Vec2<f64> = v.xy();
//! let zx: Vec2<f64> = v.zx();
//!
//! assert_eq!(xy, Vec2::new(1.0, 2.0));
//! assert_eq!(zx, Vec2::new(3.0, 1.0));
//! ```
//!
//! #### Transforms with matrices
//!
//! [`Mat<C, R, T>`](Mat) has `C` columns and `R` rows, named like WGSL's `matCxR`:
//! [`Mat2x2`] through [`Mat4x4`] cover every size from 2 to 4. Matrices are column-major
//! and multiply a column vector on the right; `*` between matrices works for any
//! compatible shapes (`Mat<C, R> * Mat<K, C>` is a `Mat<K, R>`). Build square ones from
//! the helper constructors ([`offset`](Mat4x4::offset), [`scale`](Mat4x4::scale), the
//! `rotation_*` family) and apply them with `*`.
//!
//! ```
//! use aphyn_math::{Mat2x3, Mat3x2, Mat3x3, Mat4x4, Vec3, Vec4};
//!
//! let translate = Mat4x4::<f32>::offset(Vec3::new(1.0, 2.0, 3.0));
//! let point = translate * Vec4::new(0.0, 0.0, 0.0, 1.0);
//!
//! assert_eq!(point, Vec4::new(1.0, 2.0, 3.0, 1.0));
//!
//! let product: Mat3x3<i32> = Mat2x3::IDENTITY * Mat3x2::IDENTITY;
//! ```
//!
//! #### Affine transforms with Mat4x3
//!
//! [`Mat4x3`] is a scale-rotation [`Mat3x3`] plus an offset column, with an implicit
//! `[0, 0, 0, 1]` bottom row. Use it instead of [`Mat4x4`] wherever no projection is
//! involved: it is 48 bytes instead of 64 and skips the fourth row and the `w` divide.
//! It has no operators; apply it with [`transform_point`](Mat4x3::transform_point) /
//! [`transform_dir`](Mat4x3::transform_dir) and chain with [`combine`](Mat4x3::combine)
//! (`a.combine(&b)` is `a * b`, so `b` applies first). [`into_4x4`](Mat4x3::into_4x4)
//! widens it to feed a projection.
//!
//! ```
//! use aphyn_math::{Mat3x3, Mat4x3, Vec3};
//!
//! let local_to_parent = Mat3x3::<f32>::scale(Vec3::splat(2.0)).into_4x3_with_offset(Vec3::new(1.0, 0.0, 0.0));
//! let parent_to_world = Mat4x3::offset(Vec3::new(0.0, 5.0, 0.0));
//! let local_to_world = parent_to_world.combine(&local_to_parent);
//!
//! assert_eq!(local_to_world.transform_point(Vec3::new(1.0, 1.0, 0.0)), Vec3::new(3.0, 7.0, 0.0));
//! assert_eq!(local_to_world.transform_dir(Vec3::new(1.0, 0.0, 0.0)), Vec3::new(2.0, 0.0, 0.0));
//!
//! let world_to_local = local_to_world.inverse().unwrap();
//! assert_eq!(world_to_local.transform_point(Vec3::new(3.0, 7.0, 0.0)), Vec3::new(1.0, 1.0, 0.0));
//! ```
//!
//! #### Inverting a matrix
//!
//! [`inverse`](Mat3x3::inverse) returns [`None`] for a singular (zero-determinant)
//! matrix.
//!
//! ```
//! use aphyn_math::Mat3x3;
//!
//! let rotation = Mat3x3::<f32>::rotation_z(std::f64::consts::FRAC_PI_2);
//! let inverse = rotation.inverse().expect("rotations are invertible");
//!
//! let _identity_ish = rotation * inverse;
//! ```
//!
//! #### Rotations with quaternions
//!
//! [`Quat`] builds rotations from an axis and angle, from per-axis angles, or
//! from a look direction, and converts to and from a [`Mat3x3`].
//!
//! ```
//! use aphyn_math::{Quat, Vec3};
//!
//! let yaw = Quat::<f32>::rotation_axis_angle(Vec3::new(0.0, 1.0, 0.0), std::f64::consts::PI);
//! let matrix = yaw.to_matrix();
//! let chained = yaw * Quat::IDENTITY;
//! ```
//!
//! [`from_euler_angles`](Quat::from_euler_angles) and
//! [`to_euler_angles`](Quat::to_euler_angles) convert between a rotation and
//! per-axis angles (radians). The [`RotationOrder3D`] is the order the rotations
//! are *applied* in, so [`Xyz`](RotationOrder3D::Xyz) means X first, then Y, then
//! Z. The angles are indexed by axis (`.x` is always the X angle), whatever the
//! order.
//!
//! ```
//! use aphyn_math::{Quat, RotationOrder3D, Vec3};
//!
//! let angles = Vec3::new(0.3, -0.7, 1.1);
//! let (rx, ry, rz) = (Quat::<f64>::rotation_x(angles.x), Quat::rotation_y(angles.y), Quat::rotation_z(angles.z));
//!
//! let cases = [
//!     (rz * ry * rx, RotationOrder3D::Xyz),
//!     (ry * rz * rx, RotationOrder3D::Xzy),
//!     (rz * rx * ry, RotationOrder3D::Yxz),
//!     (rx * rz * ry, RotationOrder3D::Yzx),
//!     (ry * rx * rz, RotationOrder3D::Zxy),
//!     (rx * ry * rz, RotationOrder3D::Zyx),
//! ];
//!
//! for (q, order) in cases {
//!     assert_eq!(Quat::from_euler_angles(angles, order), q);
//!     assert!((q.to_euler_angles(order) - angles).length() < 1e-9);
//! }
//! ```
//!
//! #### Bounds and frustum culling
//!
//! [`Aabb`] is an `f32` axis-aligned box; [`transformed`](Aabb::transformed) bounds the box
//! after an affine matrix and [`union`](Aabb::union) bounds two boxes. [`Frustum::from_world_to_clip`] extracts the six inward planes of a
//! projection (times view) matrix, and [`intersects_aabb`](Frustum::intersects_aabb) is a
//! conservative test: it never rejects a box that touches the frustum, but may accept one just
//! outside a corner.
//!
//! ```
//! use aphyn_math::{Aabb, Frustum, Mat4x3, Vec3, perspective_proj_matrix};
//!
//! let frustum = Frustum::from_world_to_clip(&perspective_proj_matrix(1.5, 0.1, 100.0, 1.0));
//! let unit = Aabb::new(Vec3::splat(-0.5), Vec3::splat(0.5));
//!
//! assert!(frustum.intersects_aabb(&unit.transformed(&Mat4x3::offset(Vec3::new(0.0, 0.0, 10.0)))));
//! assert!(!frustum.intersects_aabb(&unit.transformed(&Mat4x3::offset(Vec3::new(0.0, 0.0, -10.0)))));
//! ```
//!
//! #### Interpolation
//!
//! [`lerp`] interpolates between two values, [`inv_lerp`] recovers the parameter,
//! and [`damp`] drives a value toward a target with a spring-like, frame-rate
//! independent response (it updates the caller's velocity in place).
//!
//! ```
//! use aphyn_math::{damp, inv_lerp, lerp};
//!
//! assert_eq!(lerp(0.0, 10.0, 0.5), 5.0);
//! assert_eq!(inv_lerp(0.0, 10.0, 5.0), 0.5);
//!
//! let mut velocity = 0.0;
//! let smoothed = damp(0.0, 10.0, &mut velocity, 0.3, 1.0, 1.0 / 60.0);
//! ```
//!
//! #### Parsing colors
//!
//! The `parse_color_*` functions decode hex strings (with or without a leading
//! `#`) into `u8` or normalized `f32` channels, and are usable in `const`
//! contexts.
//!
//! The `rgb` variants read the first 6 hex digits after the optional `#`, the
//! `rgba` variants the first 8. A shorter input returns `None`; anything past
//! those digits is ignored without being checked, so an `rgb` parser accepts an
//! RGBA string and drops its alpha.
//!
//! ```
//! use aphyn_math::{parse_color_rgb_f32, parse_color_rgb_u8, parse_color_rgba_f32};
//!
//! assert_eq!(parse_color_rgb_u8("#ff8800"), Some([0xff, 0x88, 0x00]));
//! assert_eq!(parse_color_rgba_f32("00000000"), Some([0.0, 0.0, 0.0, 0.0]));
//!
//! assert_eq!(parse_color_rgb_f32("#ff000080"), Some([1.0, 0.0, 0.0]));
//! assert_eq!(parse_color_rgb_u8("#ff8800 trailing text"), Some([0xff, 0x88, 0x00]));
//! assert_eq!(parse_color_rgba_f32("#ff0000"), None);
//! ```
//!
//! These parsers only scale the digits to `0..=1`. Colors written in sRGB (design
//! tools, CSS) must be converted before they reach a renderer that works in linear
//! space: [`parse_color_srgba_to_linear_f32`] parses and converts the color channels
//! (alpha is kept as is), and [`srgb_to_linear`] converts a single channel. Neither
//! is `const`.
//!
//! ```
//! use aphyn_math::{parse_color_srgba_to_linear_f32, srgb_to_linear};
//!
//! assert_eq!(srgb_to_linear(0.0), 0.0);
//! assert!((srgb_to_linear(0.5) - 0.2140).abs() < 1e-4);
//! let [r, g, b, a] = parse_color_srgba_to_linear_f32("#ffffff80").unwrap();
//! assert_eq!([r, g, b], [1.0, 1.0, 1.0]);
//! assert!((a - 128.0 / 255.0).abs() < 1e-6);
//! ```
//!
//! #### Colors
//!
//! [`Color`] is the engine's color: linear RGBA `f32` channels `r`, `g`, `b`, `a`, the space
//! shaders and the UI work in (channels may exceed 1 for HDR values). It is `repr(C)` and
//! [`AllBitsInit`](aphyn_utils::mem::AllBitsInit), so it can be uploaded to the GPU as a `vec4<f32>`,
//! and converts to and from `Vec4<f32>` and `[f32; 4]`. `Default` is [`Color::WHITE`].
//!
//! Conversions to what an artist sees go through sRGB: [`Color::from_srgb`] / [`Color::to_srgb`]
//! (alpha is never gamma-encoded, [`linear_to_srgb`] is the inverse of [`srgb_to_linear`]),
//! [`Color::from_srgba_hex`] (`#RRGGBB` or `#RRGGBBAA`, `#` optional) / [`Color::to_srgba_hex`]
//! (`#RRGGBBAA`, channels clamped), and [`Color::to_hsv`] / [`Color::from_hsv`] (`[h, s, v, a]`
//! of the sRGB-encoded color, all in `0..=1`; channels are clamped to `0..=1` first).
//!
//! ```
//! use aphyn_math::Color;
//!
//! let orange = Color::from_srgba_hex("#FF8000").unwrap();
//! assert_eq!(orange.to_srgba_hex(), "#FF8000FF");
//! assert!((orange.g - 0.2158).abs() < 1e-3);
//!
//! let [h, s, v, a] = orange.to_hsv();
//! assert!((h - 30.0 / 360.0).abs() < 1e-3 && (s - 1.0).abs() < 1e-6 && (v - 1.0).abs() < 1e-6 && a == 1.0);
//! assert_eq!(Color::from_hsv([h, s, v, a]).to_srgba_hex(), "#FF8000FF");
//!
//! assert_eq!(Color::from_srgba_hex("#12"), None);
//! ```
//!
//! #### Solving small equations
//!
//! [`eq_linear`] and [`eq_quadratic`] return result enums that distinguish no
//! solution, every value, and one or two concrete roots.
//!
//! ```
//! use aphyn_math::{eq_quadratic, QuadraticEquationResult};
//!
//! // x^2 - 3x + 2 = 0  ->  roots 1 and 2
//! match eq_quadratic(1.0, -3.0, 2.0) {
//!     QuadraticEquationResult::Double(roots) => assert_eq!(roots, [1.0, 2.0]),
//!     _ => unreachable!(),
//! }
//! ```
//!
//! # How to maintain
//!
//! #### Scalar traits
//!
//! [`Primitive`] and [`Number`] are *sealed* (their supertrait `Sealed` is
//! private), so downstream crates cannot implement them. [`Primitive`] supplies
//! `ZERO`/`ONE` and `into_f64`, and is implemented for every scalar including
//! [`bool`] and [`char`]; [`Number`] adds the arithmetic operator bounds plus
//! `from_f64`, and is implemented only for the numeric types. The two `*_f64`
//! conversions are the bridge used wherever a real-valued result is needed —
//! e.g. [`length`](Vec3::length) always returns [`f64`] regardless of `T`. The
//! `length`/`length_sq` names are flagged for a possible rename to `magnitude`
//! (see the `// todo` comments in `vec.rs`).
//!
//! #### Vector layout and the array views
//!
//! Each vector is `#[repr(C)]` with named fields, and the `as_array` /
//! `from_array_ref` / `into_array` views reinterpret that struct as a `[T; N]`
//! through pointer casts (`ManuallyDrop` for the by-value moves). This relies on
//! the C layout matching a plain array, so the field order and `repr(C)` must not
//! change. Vectors are marked [`AllBitVariationsValid`](aphyn_utils::mem) and
//! [`AllBitsInit`](aphyn_utils::mem) when `T` is, which lets them be uploaded as
//! raw bytes. The whole `Vec*` surface is generated by the `vec_impl!` macro;
//! edit the macro body, not per-type copies.
//!
//! #### Swizzle generation
//!
//! The swizzle accessors are emitted by the `aphyn_swizzling::swizzling!{}`
//! proc-macro invocation in `vec.rs`, which generates every reorder/resize of
//! 2-, 3-, and 4-component vectors. A slot named `n` is not read from the source
//! vector; it becomes an extra function parameter, so a method like `xyn` widens
//! a `Vec2` to a `Vec3` by appending the supplied value.
//!
//! #### Matrix storage
//!
//! [`Mat<C, R, T>`](Mat) stores `[[T; R]; C]` **column-major**: `data[x]` is column `x`, so
//! `mat[(x, y)]` and `mat[x][y]` address column `x`, row `y`. This matches WGSL's
//! `matCxR` and the GPU value impls in `aphyn_render`. [`col`](Mat::col) returns a borrow
//! and is cheap; [`row`](Mat::row) copies elements out of each column and is therefore a
//! rebuild, not a view. The `Mat2x2`..`Mat4x4` aliases live in `mat.rs`; the
//! dimension-specific methods live in `mat2x2.rs`, `mat3x3.rs`, `mat4x4.rs` and
//! `mat4x3.rs`. The matrix product is one generic impl (`Mat<C, R> * Mat<K, C>`),
//! row-of-`self` dotted with column-of-`rhs`; `Mul<VecN>` exists only for square
//! matrices. [`IDENTITY`](Mat::IDENTITY) puts ones on the diagonal for any shape, and
//! [`transposed`](Mat::transposed) returns the `Mat<R, C>`, while the in-place
//! [`transpose`](Mat::transpose) is square-only.
//!
//! [`Mat4x3`] deliberately has no `*`: `Mat4x3 * Mat4x3` doesn't fit the generic
//! product (it relies on the implicit bottom row), and `Mat4x3 * Vec3` would be ambiguous
//! between point and direction. [`combine`](Mat4x3::combine) and
//! [`inverse`](Mat4x3::inverse) handle the implicit row explicitly (the inverse is
//! `inv(M)` with offset `-inv(M) * offset`). [`Mat4x4::to_affine_lossy`] drops the bottom
//! row and is only exact for affine input.
//!
//! #### Determinants and inverses
//!
//! [`inverse`](Mat3x3::inverse) uses the adjugate method: build the matrix of
//! [`minors`](Mat3x3::minors), apply [`cofactor`](Mat3x3::cofactor) sign flips,
//! [`transpose`](Mat::transpose), then divide by the [`determinant`](Mat3x3::determinant),
//! returning [`None`] when the determinant is zero. `minors` is computed via
//! `ignored`, which drops one row and column using the private
//! [`ignored_element`](Mat) index-shift helper. `cofactor` multiplies by
//! `ZERO - ONE`, so it is only meaningful for signed element types (noted with a
//! `// todo: only for signed`).
//!
//! #### Quaternions
//!
//! [`Quat`] is `#[repr(C)]` `(x, y, z, w)` and reuses [`Vec4`]'s array view for
//! [`normalized`](Quat::normalized). [`to_matrix`](Quat::to_matrix) /
//! [`from_matrix`](Quat::from_matrix) carry `// todo: check (maybe need
//! transposing)` comments — the column/row convention there has not been fully
//! verified against the column-major [`Mat3x3`]. [`look_rotation`](Quat::look_rotation)
//! falls back to alternate up axes when `forward` is parallel to `up`, and the
//! multiplication order in `Mul` composes `rhs` then `self`.
//!
//! [`to_euler_angles`](Quat::to_euler_angles) is a Tait-Bryan extractor driven by
//! the axis indices of the [`RotationOrder3D`]. It builds the rotation matrix itself in
//! [`f64`] (independent of `to_matrix`'s unverified convention) and scales by
//! `2 / |q|²`, so the input need not be normalized. The parity of the order
//! flips the signs. Near gimbal lock (|sin| of the middle angle within `1e-6` of
//! 1) the first angle is forced to 0 and the last absorbs the rotation.
//!
//! #### Projection and assorted free functions
//!
//! [`perspective_proj_matrix`] builds a perspective matrix from fov/near/far/aspect;
//! an earlier formulation is kept commented out above the active one.
//! [`orthographic_proj_matrix`] is its orthographic counterpart, taking the full view
//! height instead of fov. Both are column-major (each inner array of `from_array` is a
//! column), left-handed, and map view-space z in `[near, far]` to depth `[1, 0]` (reversed Z:
//! near is 1, far is 0, so depth tests use `GreaterEqual` and depth buffers clear to 0).
//! [`into_matrix4x3_with_pos`] embeds a [`Mat3x3`] rotation plus a [`Vec3`]
//! translation into a [`Mat4x3`]. The free slice helpers (`dot`, `cross`,
//! `normalized`, `lerp_slice`, …) operate on `[T; N]` directly and back the
//! method versions; the standing `// todo`s suggest loosening their [`Number`]
//! bound and making more of them `const`.
//!
//! #### Bounds
//!
//! [`Aabb::transformed`] is Arvo's method: the center goes through the matrix, each new
//! half-extent is the absolute upper-left 3x3 times the old ones (so projective matrices are not
//! supported). [`Frustum`] planes are Gribb–Hartmann combinations of the matrix rows (`w ± x`,
//! `w ± y`, `z`, `w − z`), matching wgpu's clip depth `[0, w]`; with reversed Z the `z` plane is
//! the far one and `w − z` the near one. Planes are not normalized, which only scales the test.
//! The box test checks the corner farthest along each plane normal.
//!
//! #### Equation results
//!
//! [`LinearEquationResult`] and [`QuadraticEquationResult`] separate the
//! degenerate cases (`None` for no solution, `Any` for an identity) from the
//! concrete roots, so callers must match rather than assume a root exists.
//!
//! #### Serialization
//!
//! Vectors, quaternions and [`Color`] derive [`Serialize`](serde::Serialize)/[`Deserialize`](serde::Deserialize),
//! but [`Mat`] has hand-written impls that encode the matrix as a sequence of
//! column sequences, deserializing through a `StackVec`-backed visitor. This crate
//! does not depend on `aphyn_serialization`; the engine's own `Serializable`
//! impls for these types live in that crate instead.

mod bounds;
mod colors;
mod equations;
mod mat;
mod mat2x2;
mod mat3x3;
mod mat4x3;
mod mat4x4;
mod num;
mod quat;
mod vec;

pub use bounds::*;
pub use colors::*;
pub use equations::*;
pub use mat::*;
pub use num::*;
pub use quat::*;
pub use vec::*;

pub const fn into_matrix4x3_with_pos<T: Primitive>(mat: Mat3x3<T>, pos: Vec3<T>) -> Mat4x3<T> {
    Mat4x3::from_scale_rotation_offset(mat, pos)
}

pub fn perspective_proj_matrix(fov: f32, near: f32, far: f32, aspect: f32) -> Mat4x4<f32> {
    // todo
    // let s = -1.0 / ((fov / 2.0).tan());

    // Mat4x4::<f32>::from_array([
    //     [s, 0.0, 0.0, 0.0],
    //     [0.0, s, 0.0, 0.0],
    //     [0.0, 0.0, (-far / (far - near)), 1.0],
    //     [0.0, 0.0, ((-far * near) / (far - near)), 0.0],
    // ])

    let s = 1.0 / ((fov / 2.0).tan());

    Mat4x4::<f32>::from_array([
        [(s / aspect), 0.0, 0.0, 0.0],
        [0.0, s, 0.0, 0.0],
        [0.0, 0.0, (-near / (far - near)), 1.0],
        [0.0, 0.0, ((far * near) / (far - near)), 0.0],
    ])
}

pub fn orthographic_proj_matrix(height: f32, near: f32, far: f32, aspect: f32) -> Mat4x4<f32> {
    let s = 2.0 / height;

    Mat4x4::<f32>::from_array([
        [(s / aspect), 0.0, 0.0, 0.0],
        [0.0, s, 0.0, 0.0],
        [0.0, 0.0, (-1.0 / (far - near)), 0.0],
        [0.0, 0.0, (far / (far - near)), 1.0],
    ])
}

pub fn lerp<T: Number>(a: T, b: T, t: T) -> T {
    a + (b - a) * t
}

pub fn inv_lerp<T: Number>(a: T, b: T, x: T) -> T {
    (x - a) / (b - a)
}

pub fn damp(
    current: f32,
    target: f32,
    velocity: &mut f32,
    smooth_time: f32,
    damping: f32,
    delta_time: f32,
) -> f32 {
    let smooth_time = smooth_time.max(1e-4);
    let omega = 2.0 / smooth_time;

    // Let the damping be fully free (negative included!)
    let zeta = damping;

    // Solve as usual for displacement from target
    let x0 = current - target;
    let v0 = *velocity;
    let t = delta_time;

    let new_x;
    let new_v;

    if zeta < 1.0 {
        // Underdamped **OR negative damping**
        //
        // For negative ζ, the exponent becomes POSITIVE
        // and the oscillation amplitude grows each frame.
        let omega_d_sq = 1.0 - zeta * zeta;
        let omega_d = if omega_d_sq > 0.0 {
            omega * omega_d_sq.sqrt()
        } else {
            // If ζ < -1, we switch into real exponent regime
            // (it will be handled below)
            0.0
        };

        if omega_d_sq > 0.0 {
            // Underdamped branch (ζ < 1)
            let exp = (-zeta * omega * t).exp();

            let c1 = x0;
            let c2 = (v0 + zeta * omega * x0) / omega_d;

            let cos = (omega_d * t).cos();
            let sin = (omega_d * t).sin();

            new_x = exp * (c1 * cos + c2 * sin);
            new_v = exp * (-zeta * omega * (c1 * cos + c2 * sin)
                + (-c1 * omega_d * sin + c2 * omega_d * cos));
        } else {
            // ζ <= -1: real exponential instability (no oscillation)
            let tmp = (zeta * zeta - 1.0).sqrt();
            let r1 = -omega * (zeta - tmp);
            let r2 = -omega * (zeta + tmp);

            let denom = r1 - r2;
            let c1 = (v0 - r2 * x0) / denom;
            let c2 = x0 - c1;

            let e1 = (r1 * t).exp();
            let e2 = (r2 * t).exp();

            new_x = c1 * e1 + c2 * e2;
            new_v = c1 * r1 * e1 + c2 * r2 * e2;
        }
    } else if (zeta - 1.0).abs() < 1e-6 {
        // Critical damping
        let exp = (-omega * t).exp();
        let c1 = x0;
        let c2 = v0 + omega * x0;

        new_x = (c1 + c2 * t) * exp;
        new_v = exp * (c2 - omega * (c1 + c2 * t));
    } else {
        // Overdamped
        let tmp = (zeta * zeta - 1.0).sqrt();
        let r1 = -omega * (zeta - tmp);
        let r2 = -omega * (zeta + tmp);

        let denom = r1 - r2;
        let c1 = (v0 - r2 * x0) / denom;
        let c2 = x0 - c1;

        let e1 = (r1 * t).exp();
        let e2 = (r2 * t).exp();

        new_x = c1 * e1 + c2 * e2;
        new_v = c1 * r1 * e1 + c2 * r2 * e2;
    }

    *velocity = new_v;
    target + new_x
}