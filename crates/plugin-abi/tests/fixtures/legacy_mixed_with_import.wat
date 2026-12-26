(module
  (import "env" "abort" (func (param i32 i32 i32 i32)))
  (memory (export "memory") 1)
  (func (export "ec_run") (param i32) (result i32) local.get 0)
  (func (export "pc_run") (param i32) (result i32) local.get 0)
)
