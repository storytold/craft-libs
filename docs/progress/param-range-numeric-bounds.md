# Independent numeric bounds for range rows

`Param::numeric_range` lets a range row keep a useful slider track while accepting a wider numeric domain in its number field, automation and remembered values. The option applies to inline, stacked and popup sliders. It preserves the original track, codecs, units, explicit step rules and the default step the track's length implies; rows without the option retain their existing bounds.

The bounds must be finite and contain the track. Opening a stored value outside the track leaves its precision intact; editing the slider returns the value to its physical range. Integration trials exercise real typing and arrow keys, automation validation, remembered values and physical track clicks in all three layouts.
