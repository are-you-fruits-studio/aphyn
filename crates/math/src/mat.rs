use std::{
    marker::PhantomData,
    mem::ManuallyDrop,
    ops::{Index, IndexMut, Mul},
};

use aphyn_utils::{
    mem::{AllBitVariationsValid, AllBitsInit},
    stack_vec::StackVec,
};
use serde::{Deserialize, Serialize, de::Visitor, ser::SerializeSeq};

use crate::{Primitive, num::Number};

/// Column-major: `C` columns of `R` rows.
#[derive(Copy, Clone, Debug, PartialEq, Hash)]
#[repr(transparent)]
pub struct Mat<const C: usize, const R: usize, T> {
    data: [[T; R]; C],
}

pub type Mat2x2<T> = Mat<2, 2, T>;
pub type Mat2x3<T> = Mat<2, 3, T>;
pub type Mat2x4<T> = Mat<2, 4, T>;
pub type Mat3x2<T> = Mat<3, 2, T>;
pub type Mat3x3<T> = Mat<3, 3, T>;
pub type Mat3x4<T> = Mat<3, 4, T>;
pub type Mat4x2<T> = Mat<4, 2, T>;
pub type Mat4x3<T> = Mat<4, 3, T>;
pub type Mat4x4<T> = Mat<4, 4, T>;

impl<const C: usize, const R: usize, T> Default for Mat<C, R, T>
where
    [[T; R]; C]: Default,
{
    fn default() -> Self {
        Self {
            data: Default::default(),
        }
    }
}

impl<const C: usize, const R: usize, T> Mat<C, R, T> {
    #[inline]
    pub const fn from_array(data: [[T; R]; C]) -> Self {
        Self { data }
    }
    #[inline]
    pub const fn as_array(&self) -> &[[T; R]; C] {
        &self.data
    }
    #[inline]
    pub const fn as_array_mut(&mut self) -> &mut [[T; R]; C] {
        &mut self.data
    }

    pub const fn try_col(&self, x: usize) -> Option<&[T; R]> {
        if x >= C {
            return None;
        }

        Some(&self.data[x])
    }

    #[inline]
    pub const fn col(&self, x: usize) -> &[T; R] {
        &self.data[x]
    }

    pub const fn try_col_mut(&mut self, x: usize) -> Option<&mut [T; R]> {
        if x >= C {
            return None;
        }

        Some(&mut self.data[x])
    }

    #[inline]
    pub const fn col_mut(&mut self, x: usize) -> &mut [T; R] {
        &mut self.data[x]
    }
}

impl<const C: usize, const R: usize, T: Primitive> Mat<C, R, T> {
    #[inline]
    pub const fn into_array(self) -> [[T; R]; C] {
        self.data
    }

    pub const fn try_row(&self, y: usize) -> Option<[T; C]> {
        if y >= R {
            return None;
        }

        Some(self.row(y))
    }

    pub const fn row(&self, y: usize) -> [T; C] {
        let mut array = [T::ZERO; C];

        let mut i = 0;

        while i < C {
            array[i] = self.data[i][y];
            i += 1;
        }

        array
    }

    pub const fn get(&self, x: usize, y: usize) -> Option<&T> {
        if x >= C || y >= R {
            return None;
        }

        Some(&self.data[x][y])
    }

    pub const fn get_mut(&mut self, x: usize, y: usize) -> Option<&mut T> {
        if x >= C || y >= R {
            return None;
        }

        Some(&mut self.data[x][y])
    }

    #[inline]
    pub const fn splat(v: T) -> Self {
        Self::from_array([[v; R]; C])
    }

    pub const fn transposed(&self) -> Mat<R, C, T> {
        let mut mat = Mat::<R, C, T>::splat(T::ZERO);

        let mut i = 0;
        while i < C {
            let mut j = 0;
            while j < R {
                mat.data[j][i] = self.data[i][j];
                j += 1;
            }
            i += 1;
        }

        mat
    }

    pub const IDENTITY: Self = {
        let mut mat = Self::splat(T::ZERO);

        let mut i = 0;
        while i < C && i < R {
            mat.data[i][i] = T::ONE;
            i += 1;
        }

        mat
    };
}

impl<const N: usize, T: Primitive> Mat<N, N, T> {
    pub const fn transpose(&mut self) {
        let mut i = 0;

        while i < N {
            let mut j = 0;

            while j < i {
                (self.data[i][j], self.data[j][i]) = (self.data[j][i], self.data[i][j]);

                j += 1;
            }

            i += 1;
        }
    }

    pub(crate) const fn ignored_element(&self, ignored_x: usize, ignored_y: usize, index_x: usize, index_y: usize) -> T {
        let data = self.as_array();

        data[index_x + (ignored_x <= index_x) as usize][index_y + (ignored_y <= index_y) as usize]
    }
}

impl<const C: usize, const R: usize, T: Primitive> From<Mat<C, R, T>> for [[T; R]; C] {
    #[inline]
    fn from(data: Mat<C, R, T>) -> Self {
        data.into_array()
    }
}

impl<const C: usize, const R: usize, T: Primitive> From<[[T; R]; C]> for Mat<C, R, T> {
    #[inline]
    fn from(data: [[T; R]; C]) -> Self {
        Self::from_array(data)
    }
}

impl<const C: usize, const R: usize, T: Primitive> Index<(usize, usize)> for Mat<C, R, T> {
    type Output = T;

    #[inline]
    fn index(&self, (x, y): (usize, usize)) -> &Self::Output {
        &self.data[x][y]
    }
}

impl<const C: usize, const R: usize, T: Primitive> IndexMut<(usize, usize)> for Mat<C, R, T> {
    #[inline]
    fn index_mut(&mut self, (x, y): (usize, usize)) -> &mut Self::Output {
        &mut self.data[x][y]
    }
}

impl<const C: usize, const R: usize, T: Primitive> Index<usize> for Mat<C, R, T> {
    type Output = [T; R];

    #[inline]
    fn index(&self, i: usize) -> &Self::Output {
        &self.data[i]
    }
}

impl<const C: usize, const R: usize, T: Primitive> IndexMut<usize> for Mat<C, R, T> {
    #[inline]
    fn index_mut(&mut self, i: usize) -> &mut Self::Output {
        &mut self.data[i]
    }
}

impl<const C: usize, const R: usize, T: Number> Mul<T> for Mat<C, R, T> {
    type Output = Mat<C, R, T>;

    fn mul(mut self, rhs: T) -> Self::Output {
        for column in &mut self.data {
            for v in column {
                *v *= rhs;
            }
        }

        self
    }
}

impl<const K: usize, const C: usize, const R: usize, T: Number> Mul<Mat<K, C, T>> for Mat<C, R, T> {
    type Output = Mat<K, R, T>;

    fn mul(self, rhs: Mat<K, C, T>) -> Self::Output {
        let mut out = Mat::<K, R, T>::splat(T::ZERO);

        for k in 0..K {
            for r in 0..R {
                let mut sum = T::ZERO;
                for c in 0..C {
                    sum = sum + self.data[c][r] * rhs.data[k][c];
                }
                out.data[k][r] = sum;
            }
        }

        out
    }
}

unsafe impl<const C: usize, const R: usize, T: AllBitVariationsValid> AllBitVariationsValid for Mat<C, R, T> {}
unsafe impl<const C: usize, const R: usize, T: AllBitsInit> AllBitsInit for Mat<C, R, T> {}

struct SerializableMatColumn<'a, const R: usize, T> {
    data: &'a [T; R],
}

impl<'a, const R: usize, T: Serialize> Serialize for SerializableMatColumn<'a, R, T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(R))?;

        for i in self.data {
            seq.serialize_element(i)?
        }

        seq.end()
    }
}

impl<const C: usize, const R: usize, T: Serialize> Serialize for Mat<C, R, T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(C))?;

        for i in &self.data {
            let column = SerializableMatColumn { data: i };
            seq.serialize_element(&column)?
        }

        seq.end()
    }
}

#[repr(transparent)]
struct DeserializableMatColumn<const R: usize, T> {
    data: [T; R],
}

struct ArrayVisitor<const N: usize, T> {
    _phantom: PhantomData<fn([T; N]) -> [T; N]>,
}

impl<'de, const N: usize, T: Deserialize<'de>> Visitor<'de> for ArrayVisitor<N, T> {
    type Value = [T; N];

    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
        formatter.write_str("[T; N]")
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut array = StackVec::<T, N>::new();

        for _ in 0..N {
            let Some(element) = seq.next_element::<T>()? else {
                // todo: return error instead of panic.
                panic!("failed to deserialize array");
            };

            array.push(element).ok().unwrap();
        }

        Ok(array.try_into_array().ok().unwrap())
    }
}

impl<'de, const R: usize, T: Deserialize<'de>> Deserialize<'de> for DeserializableMatColumn<R, T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(DeserializableMatColumn {
            data: deserializer.deserialize_seq(ArrayVisitor::<R, T> { _phantom: PhantomData })?,
        })
    }
}

impl<'de, const C: usize, const R: usize, T: Deserialize<'de>> Deserialize<'de> for Mat<C, R, T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let columns_array =
            deserializer.deserialize_seq(ArrayVisitor::<C, DeserializableMatColumn<R, T>> { _phantom: PhantomData })?;

        let array = unsafe {
            let columns_array = ManuallyDrop::new(columns_array);

            let array_ptr = &raw const columns_array;
            let array_ptr = array_ptr as *const [[T; R]; C];

            array_ptr.read()
        };

        Ok(Mat::from_array(array))
    }
}
