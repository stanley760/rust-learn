// #[macro_export] 把宏导出到 crate 根，其他 crate（包括本包的 bin）
// 才能通过 `use macro_define::vec_strs;` 引入。
#[macro_export]
macro_rules! vec_strs {
    // 匹配以逗号分隔的任意多个表达式，并允许末尾多一个逗号。
    ( $( $e:expr ),* $(,)? ) => {
        {
            let mut vec = Vec::new();
            $(
                vec.push(format!("{}", $e));
            )*
            vec
        }
    };
}