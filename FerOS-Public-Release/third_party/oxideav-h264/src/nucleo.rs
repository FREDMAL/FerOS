//! Fer: os tipos do `oxideav-core` que o decodificador usa, reduzidos ao necessário.
use crate::prelude::*;

#[derive(Clone, Debug)]
pub enum Error { Invalid(String), NeedMore, Eof }
impl Error { pub fn invalid(s: impl Into<String>) -> Error { Error::Invalid(s.into()) } }
impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self { Error::Invalid(s) => f.write_str(s), Error::NeedMore => f.write_str("need more data"), Error::Eof => f.write_str("end of stream") }
    }
}
pub type Result<T> = core::result::Result<T, Error>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodecId;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rational { pub num: i64, pub den: i64 }
impl Rational { pub fn new(num: i64, den: i64) -> Rational { Rational { num, den } } }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeBase;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat { Gray8, Gray10Le, Gray12Le, Yuv420P, Yuv422P, Yuv444P, Yuv420P10Le, Yuv422P10Le, Yuv444P10Le, Yuv420P12Le, Yuv422P12Le, Yuv444P12Le }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColorSignal { pub primaries: u8, pub transfer: u8, pub matrix: u8, pub full_range: bool }
impl ColorSignal {
    pub fn unspecified() -> ColorSignal { ColorSignal { primaries: 2, transfer: 2, matrix: 2, full_range: false } }
    pub fn from_code_points(primaries: u8, transfer: u8, matrix: u8, full_range: bool) -> ColorSignal { ColorSignal { primaries, transfer, matrix, full_range } }
}
#[derive(Clone, Debug)]
pub struct VideoPlane { pub stride: usize, pub data: Vec<u8> }
#[derive(Clone, Debug)]
pub struct VideoFrame { pub pts: Option<i64>, pub planes: Vec<VideoPlane> }
