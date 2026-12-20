# Range fields with independent typed precision

`Param::typed_decimals` lets a range row retain fractional typed input without changing the slider track or the row’s native arrow, wheel and scrub steps. It reuses the native number field’s typing behavior in inline and popup rows. Existing rows keep their current defaults.

Original synthetic UI trials cover fractional typing, bounds and field arrows for short and wide ranges, plus pointer placement compared with an unchanged native range row.
