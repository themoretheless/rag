pub fn left() -> u8 {
    11
}
pub fn right() -> u8 {
    22
}
#[cfg(test)]
mod tests {
    #[test]
    fn covers_left() {
        let call = std::hint::black_box(super::left as fn() -> u8);
        assert_eq!(call(), 11);
    }
    #[test]
    fn covers_right() {
        assert_eq!(super::right(), 22);
    }
}
