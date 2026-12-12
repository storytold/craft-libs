' R5 extra: a page with more than 1024 shapes, to see how shape ids spill past one
' OfficeArtIDCL cluster. Usage: cscript //nologo gen_many.vbs (new16|attach) <out.pub> <count>
Option Explicit
Dim app, d, i, n, path, fso, s
Set fso = CreateObject("Scripting.FileSystemObject")
If WScript.Arguments(0) = "new16" Then
  Set app = CreateObject("Publisher.Application.16")
Else
  Set app = GetObject(, "Publisher.Application")
End If
WScript.Echo "APP Version=" & app.Version
path = WScript.Arguments(1)
n = CInt(WScript.Arguments(2))
Set d = app.NewDocument()
For i = 0 To n - 1
  Set s = d.Pages(1).Shapes.AddShape(1, 10 + (i Mod 40) * 13, 10 + (i \ 40) * 13, 10, 10)
Next
WScript.Echo "added " & d.Pages(1).Shapes.Count & " shapes; last ID=" & s.ID
If fso.FileExists(path) Then fso.DeleteFile path
d.SaveAs path, 1, False
WScript.Echo "SAVED " & path
d.Close
