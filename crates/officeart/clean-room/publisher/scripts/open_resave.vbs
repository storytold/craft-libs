' Open a .pub in Publisher 2016 (own instance), list its shapes, and re-save it.
' Usage: cscript //nologo open_resave.vbs <in.pub> <out.pub>
Option Explicit
Dim app, d, p, s, pi, i
Set app = CreateObject("Publisher.Application.16")
WScript.Echo "APP Version=" & app.Version
On Error Resume Next
Set d = app.Open(WScript.Arguments(0), True, False)
If Err.Number <> 0 Then
  WScript.Echo "OPEN FAILED " & Err.Number & " " & Err.Description
  WScript.Quit 2
End If
On Error GoTo 0
WScript.Echo "OPENED pages=" & d.Pages.Count
pi = 0
For Each p In d.Pages
  pi = pi + 1
  i = 0
  For Each s In p.Shapes
    i = i + 1
    WScript.Echo "SHAPE" & vbTab & "page" & pi & vbTab & i & vbTab & s.Name & vbTab & s.ID & vbTab & s.Left & vbTab & s.Top & vbTab & s.Width & vbTab & s.Height
  Next
Next
d.SaveAs WScript.Arguments(1), 1, False
WScript.Echo "RESAVED " & WScript.Arguments(1)
d.Close
