use hello_macro::HelloMacro;

struct Pancakes;

impl HelloMacro for Pancakes {
    fn hello_macro() {
        println!("hello macro! it's Pancakes.")
    }
}

macro_rules! S {
    ($e:expr) => {String::from($e)};
}

fn main() {
    Pancakes::hello_macro();
    let world = S!("World");
    println!("Hello, {}!", world);
}