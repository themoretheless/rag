pub struct User;
impl User {
    pub fn save(&self) -> u8 {
        7
    }
}
pub struct Other;
impl Other {
    pub fn save(&self) -> u8 {
        9
    }
}
pub struct Holder {
    pub inner: User,
}
#[cfg(not(test))]
pub fn selected() -> u8 {
    1
}
#[cfg(all(test, feature = "fast"))]
pub fn selected() -> u8 {
    2
}
#[cfg(all(test, not(feature = "fast")))]
pub fn selected() -> u8 {
    3
}
pub fn normal_route(holder: Holder) -> u8 {
    let Holder { inner } = holder;
    inner.save() + selected()
}
#[cfg(test)]
mod checks {
    use super::*;
    fn through(holder: Holder) -> u8 {
        let Holder { inner } = holder;
        inner.save()
    }
    #[test]
    fn tests_api() {
        assert_eq!(through(Holder { inner: User }), 7);
        assert_eq!(normal_route(Holder { inner: User }), 9);
        assert_eq!(selected(), 2);
        let _ = std::mem::size_of::<User>();
    }
}
