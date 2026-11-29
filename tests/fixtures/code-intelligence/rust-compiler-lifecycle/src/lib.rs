pub struct User;
impl User { pub fn save(&self)->u8 {7} }
pub struct Holder { pub inner:User }
pub fn run(holder:Holder)->u8 { let Holder { inner }=holder; inner.save() }
#[test] fn proof(){assert_eq!(run(Holder{inner:User}),7);}
