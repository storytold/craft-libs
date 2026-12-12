' Open a .pub in Publisher 2016 (own instance), report line/fill state of every page shape,
' then re-save to <out.pub>.
' Usage: cscript //nologo open_query.vbs <in.pub> <out.pub>
Option Explicit
Dim app, d, s
Set app = CreateObject("Publisher.Application.16")
On Error Resume Next
Set d = app.Open(WScript.Arguments(0), True, False)
If Err.Number <> 0 Then
  WScript.Echo "OPEN FAILED " & Err.Number & " " & Err.Description
  WScript.Quit 2
End If
On Error GoTo 0
For Each s In d.Pages(1).Shapes
  WScript.Echo "SHAPE " & s.ID & " Line.Visible=" & s.Line.Visible & " Line.Weight=" & s.Line.Weight & " Fill.Visible=" & s.Fill.Visible
Next
d.SaveAs WScript.Arguments(1), 1, False
WScript.Echo "RESAVED " & WScript.Arguments(1)
d.Close
