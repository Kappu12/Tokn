use tokn::collector::{Roots, run};
fn main() {
    run(Roots::default(), false, |s| {
        println!("{}", s.summary());
        true
    });
}
