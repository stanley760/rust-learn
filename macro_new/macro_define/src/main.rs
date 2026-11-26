// lib.rs 中的 macro_rules! 需要带 #[macro_export] 才能被其他 crate 使用；
// Rust 2018+ 中导出的宏位于 crate 根，可以像普通条目一样 use 进来。
use macro_define::vec_strs;

// 等价的老写法（或想一次性引入所有宏时）：
// #[macro_use]
// extern crate macro_define;

fn main() {
    let strs: Vec<String> = vec_strs!("Hello", ",", "world", "!");
    // println! 的第一个参数必须是格式字符串字面量，宏的展开结果要放在格式串之后。
    println!("{:?}", strs.join(""));
    let fw = first_two(&strs);
    println!("{:?}", fw);
}


fn first_two(values: &[String]) -> &[String] {
    values.get(..2).unwrap_or(values)
}