pub struct User;
impl User {
    pub fn save(&self) -> u8 { 7 }
}
pub struct Other;
impl Other {
    pub fn save(&self) -> u8 { 9 }
}
pub struct Holder { pub inner: User }
pub fn destructured(holder: Holder) -> u8 {
    let Holder { inner } = holder;
    inner.save()
}
pub fn typed(value: Other) -> u8 { value.save() }
pub fn tuple(value: (User, Other)) -> u8 {
    let (user, other) = value;
    user.save() + other.save()
}
pub trait Save { fn save(&self) -> u8; }
impl Save for User { fn save(&self) -> u8 { 11 } }
pub fn generic<T: Save>(value: T) -> u8 { value.save() }
pub fn explicit(value: User) -> u8 { <User as Save>::save(&value) }
#[test]
fn independent_values() {
    assert_eq!(destructured(Holder { inner: User }), 7);
    assert_eq!(typed(Other), 9);
    assert_eq!(tuple((User, Other)), 16);
    assert_eq!(generic(User), 11);
    assert_eq!(explicit(User), 11);
}
