' Variant documents meant to change the number/kind of drawings (Escher DgContainers).
' Usage: cscript //nologo gen_variants.vbs (new16|attach) <outdir> <prefix> [names]
' Each feature is attempted with On Error Resume Next; failures are printed, not fatal.
Option Explicit
Dim mode, outDir, prefix, app, fso, d, s, onlyList, k
mode = WScript.Arguments(0)
outDir = WScript.Arguments(1)
prefix = WScript.Arguments(2)
onlyList = ""
If WScript.Arguments.Count > 3 Then onlyList = "," & WScript.Arguments(3) & ","
Set fso = CreateObject("Scripting.FileSystemObject")
If mode = "new16" Then
  Set app = CreateObject("Publisher.Application.16")
Else
  Set app = GetObject(, "Publisher.Application")
End If
WScript.Echo "APP Version=" & app.Version & " Build=" & app.Build

Function Want(n)
  Want = (onlyList = "") Or (InStr(onlyList, "," & n & ",") > 0)
End Function

Sub Chk(what)
  If Err.Number <> 0 Then
    WScript.Echo "  ERR " & what & ": " & Err.Number & " " & Err.Description
    Err.Clear
  Else
    WScript.Echo "  ok  " & what
  End If
End Sub

Sub SaveIt(name)
  Dim path
  path = outDir & "\" & prefix & "_" & name & ".pub"
  If fso.FileExists(path) Then fso.DeleteFile path
  d.SaveAs path, 1, False
  WScript.Echo "SAVED " & path & " pages=" & d.Pages.Count & " masters=" & d.MasterPages.Count
End Sub

On Error Resume Next

If Want("bg") Then
  WScript.Echo "bg: page background colour"
  Set d = app.NewDocument()
  d.Pages(1).Background.Fill.ForeColor.RGB = RGB(0, 0, 255)
  Chk "Pages(1).Background.Fill.ForeColor.RGB"
  SaveIt "page_background"
  d.Close
End If

If Want("web") Then
  WScript.Echo "web: convert to web publication"
  Set d = app.NewDocument()
  d.Pages(1).Shapes.AddShape 1, 0, 0, 72, 72
  d.ConvertPublicationType 2
  Chk "ConvertPublicationType 2"
  WScript.Echo "  PublicationType=" & d.PublicationType
  SaveIt "web_pub"
  d.Close
End If

If Want("table") Then
  WScript.Echo "table: 2x2 table"
  Set d = app.NewDocument()
  d.Pages(1).Shapes.AddTable 2, 2, 0, 0, 144, 72
  Chk "AddTable"
  SaveIt "table"
  d.Close
End If

If Want("wordart") Then
  WScript.Echo "wordart"
  Set d = app.NewDocument()
  d.Pages(1).Shapes.AddTextEffect 0, "Art", "Arial", 36, False, False, 0, 0
  Chk "AddTextEffect"
  SaveIt "wordart"
  d.Close
End If

If Want("deleted") Then
  WScript.Echo "deleted: add two rectangles, delete the first"
  Set d = app.NewDocument()
  d.Pages(1).Shapes.AddShape 1, 0, 0, 72, 72
  d.Pages(1).Shapes.AddShape 1, 144, 144, 72, 72
  d.Pages(1).Shapes(1).Delete
  Chk "Shapes(1).Delete"
  SaveIt "deleted_shape"
  d.Close
End If

If Want("spread") Then
  WScript.Echo "spread: 3 pages, two-page spread view, facing masters"
  Set d = app.NewDocument()
  d.Pages.Add 2, 1
  d.ViewTwoPageSpread = True
  Chk "ViewTwoPageSpread"
  d.MasterPages(1).IsTwoPageMaster = True
  Chk "IsTwoPageMaster"
  d.Pages(2).Shapes.AddShape 1, 0, 0, 72, 72
  SaveIt "spread"
  d.Close
End If

If Want("many_pages") Then
  WScript.Echo "many_pages: 12 pages, a rectangle on each"
  Set d = app.NewDocument()
  d.Pages.Add 11, 1
  For k = 1 To 12
    d.Pages(k).Shapes.AddShape 1, k * 10, k * 10, 72, 72
  Next
  Chk "12 pages"
  SaveIt "twelve_pages"
  d.Close
End If

If Want("flip") Then
  WScript.Echo "flip: right triangle 72x36 at (36,36), flipped horizontally and vertically"
  Set d = app.NewDocument()
  Set s = d.Pages(1).Shapes.AddShape(8, 36, 36, 72, 36)
  s.Flip 0
  Chk "Flip horizontal"
  s.Flip 1
  Chk "Flip vertical"
  WScript.Echo "SHAPE" & vbTab & prefix & "_flipped.pub" & vbTab & "page1" & vbTab & 1 & vbTab & s.Name & vbTab & s.ID & vbTab & s.Type & vbTab & s.Left & vbTab & s.Top & vbTab & s.Width & vbTab & s.Height
  SaveIt "flipped"
  d.Close
End If

If Want("rot90") Then
  WScript.Echo "rot90: rectangle 144x36 at (36,36) rotated 90 degrees"
  Set d = app.NewDocument()
  Set s = d.Pages(1).Shapes.AddShape(1, 36, 36, 144, 36)
  s.Rotation = 90
  Chk "Rotation 90"
  WScript.Echo "SHAPE" & vbTab & prefix & "_rot90.pub" & vbTab & "page1" & vbTab & 1 & vbTab & s.Name & vbTab & s.ID & vbTab & s.Type & vbTab & s.Left & vbTab & s.Top & vbTab & s.Width & vbTab & s.Height
  SaveIt "rot90"
  d.Close
End If

WScript.Echo "DONE"
