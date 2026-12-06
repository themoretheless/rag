mod account;
mod orders;

pub fn checkout() {
    orders::parse_order();
    charge();
}
fn charge() -> bool {
    account::validate();
    account::save();
    true
}

pub fn diagnostics() {
    report();
}
fn report() {}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checkout_test() {
        checkout();
    }
}
