use crate::{Mat3x3, Mat4x3, Mat4x4, Primitive, Quat, Vec3, num::Number};

impl<T: Primitive> Mat4x3<T> {
    pub const fn from_scale_rotation_offset(scale_rotation: Mat3x3<T>, offset: Vec3<T>) -> Self {
        let d = scale_rotation.as_array();

        Self::from_array([d[0], d[1], d[2], offset.into_array_const()])
    }

    pub const fn offset(offset: Vec3<T>) -> Self {
        Self::from_scale_rotation_offset(Mat3x3::IDENTITY, offset)
    }

    pub const fn scale(scale: Vec3<T>) -> Self {
        Self::from_scale_rotation_offset(Mat3x3::scale(scale), Vec3::new(T::ZERO, T::ZERO, T::ZERO))
    }

    pub const fn scale_rotation(&self) -> Mat3x3<T> {
        let d = self.as_array();

        Mat3x3::from_array([d[0], d[1], d[2]])
    }

    pub const fn offset_vec(&self) -> Vec3<T> {
        Vec3::from_array_const(self.as_array()[3])
    }

    pub const fn into_4x4(&self) -> Mat4x4<T> {
        let d = self.as_array();

        Mat4x4::from_array([
            [d[0][0], d[0][1], d[0][2], T::ZERO],
            [d[1][0], d[1][1], d[1][2], T::ZERO],
            [d[2][0], d[2][1], d[2][2], T::ZERO],
            [d[3][0], d[3][1], d[3][2], T::ONE],
        ])
    }
}

impl<T: Number> Mat4x3<T> {
    pub fn from_rotation(rotation: Quat<T>) -> Self {
        Self::from_scale_rotation_offset(rotation.to_matrix(), Vec3::splat(T::ZERO))
    }

    #[inline]
    pub fn transform_point(&self, point: Vec3<T>) -> Vec3<T> {
        self.transform_dir(point) + self.offset_vec()
    }

    #[inline]
    pub fn transform_dir(&self, dir: Vec3<T>) -> Vec3<T> {
        let d = self.as_array();

        Vec3::new(
            d[0][0] * dir.x + d[1][0] * dir.y + d[2][0] * dir.z,
            d[0][1] * dir.x + d[1][1] * dir.y + d[2][1] * dir.z,
            d[0][2] * dir.x + d[1][2] * dir.y + d[2][2] * dir.z,
        )
    }

    // `self * rhs`: `rhs` is applied first
    pub fn combine(&self, rhs: &Self) -> Self {
        Self::from_scale_rotation_offset(
            self.scale_rotation() * rhs.scale_rotation(),
            self.transform_point(rhs.offset_vec()),
        )
    }

    pub fn inverse(&self) -> Option<Self> {
        let scale_rotation = self.scale_rotation().inverse()?;
        let offset = scale_rotation * self.offset_vec();

        Some(Self::from_scale_rotation_offset(
            scale_rotation,
            Vec3::splat(T::ZERO) - offset,
        ))
    }
}

#[cfg(test)]
mod tests {
    use crate::{Mat2x3, Mat3x2, Mat3x3, Mat4x3, Mat4x4, Quat, Vec3, Vec4};

    fn approx(a: Vec3<f64>, b: Vec3<f64>) -> bool {
        (a - b).length() < 1e-9
    }

    fn sample() -> Mat4x3<f64> {
        let rotation = Quat::<f64>::rotation_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalized(), 0.7).to_matrix();

        (rotation * Mat3x3::scale(Vec3::new(2.0, 0.5, -3.0))).into_4x3_with_offset(Vec3::new(4.0, -1.0, 2.5))
    }

    #[test]
    fn transforms_match_4x4() {
        let m = sample();
        let full = m.into_4x4();
        let p = Vec3::new(0.3, -2.0, 5.0);

        let Vec4 { x, y, z, w } = full * Vec4::new(p.x, p.y, p.z, 1.0);
        assert!(approx(m.transform_point(p), Vec3::new(x, y, z)) && w == 1.0);

        let Vec4 { x, y, z, w } = full * Vec4::new(p.x, p.y, p.z, 0.0);
        assert!(approx(m.transform_dir(p), Vec3::new(x, y, z)) && w == 0.0);

        assert_eq!(full.to_affine_lossy(), m);
    }

    #[test]
    fn combine_matches_4x4_product() {
        let a = sample();
        let b = Mat4x3::offset(Vec3::new(-1.0, 3.0, 0.5)).combine(&Mat4x3::scale(Vec3::new(1.5, 2.0, 0.25)));

        let combined = a.combine(&b).into_4x4();
        let product: Mat4x4<f64> = a.into_4x4() * b.into_4x4();

        for c in 0..4 {
            assert!((Vec4::from(combined[c]) - Vec4::from(product[c])).length() < 1e-9);
        }

        let p = Vec3::new(1.0, 2.0, 3.0);
        assert!(approx(
            a.combine(&b).transform_point(p),
            a.transform_point(b.transform_point(p))
        ));
    }

    #[test]
    fn inverse_round_trips() {
        let m = sample();
        let inverse = m.inverse().unwrap();
        let p = Vec3::new(-7.0, 0.25, 3.0);

        assert!(approx(inverse.transform_point(m.transform_point(p)), p));
        assert!(approx(m.combine(&inverse).transform_point(p), p));
        assert!(Mat4x3::<f64>::scale(Vec3::new(1.0, 0.0, 1.0)).inverse().is_none());
    }

    #[test]
    fn identity_and_generic_shapes() {
        assert_eq!(Mat4x3::<f32>::IDENTITY.into_4x4(), Mat4x4::IDENTITY);

        let a = Mat2x3::<i32>::from_array([[1, 2, 3], [4, 5, 6]]);
        let b = Mat3x2::<i32>::from_array([[7, 8], [9, 10], [11, 12]]);

        assert_eq!(a.transposed(), Mat3x2::from_array([[1, 4], [2, 5], [3, 6]]));
        assert_eq!(a * b, Mat3x3::from_array([[39, 54, 69], [49, 68, 87], [59, 82, 105]]));
        assert_eq!(b * a, crate::Mat2x2::from_array([[58, 64], [139, 154]]));
        assert_eq!(a.row(2), [3, 6]);
    }
}
