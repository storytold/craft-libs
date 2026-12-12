' Generate controlled .pub test files with Publisher via late-bound COM.
' Usage:
'   cscript //nologo gen_pubs.vbs new16  <outdir> <prefix> <picture.bmp>
'       -> CreateObject("Publisher.Application.16") (starts our own instance)
'   cscript //nologo gen_pubs.vbs attach <outdir> <prefix> <picture.bmp>
'       -> GetObject(, "Publisher.Application") (attach to an instance we started
'          with "MSPUB.EXE /Automation", used for Publisher 2007)
' Writes <outdir>\<prefix>_<name>.pub and prints one TSV line per shape:
'   SHAPE <file> <page> <shapeIndex> <name> <ID> <type> <left> <top> <width> <height> (points)
' Units: Publisher COM positions are in points from the page's top-left corner.
Option Explicit
Dim mode, outDir, prefix, pic, app, fso
mode = WScript.Arguments(0)
outDir = WScript.Arguments(1)
prefix = WScript.Arguments(2)
pic = WScript.Arguments(3)
Set fso = CreateObject("Scripting.FileSystemObject")

If mode = "new16" Then
  Set app = CreateObject("Publisher.Application.16")
Else
  Set app = GetObject(, "Publisher.Application")
End If
WScript.Echo "APP Version=" & app.Version & " Build=" & app.Build & " Path=" & app.Path

Const pbFilePublication = 1
Const pbFilePublisher98 = 2
Const pbFilePublisher2000 = 3
Const msoShapeRectangle = 1
Const msoShapeOval = 9
Const pbTextOrientationHorizontal = 1

Dim onlyList
onlyList = ""
If WScript.Arguments.Count > 4 Then onlyList = "," & WScript.Arguments(4) & ","

Function Want(n)
  Want = (onlyList = "") Or (InStr(onlyList, "," & n & ",") > 0)
End Function

Function NewDoc()
  Dim d
  Set d = app.NewDocument()
  Set NewDoc = d
End Function

Sub DumpShapes(d, fname)
  Dim p, s, i, pi
  pi = 0
  WScript.Echo "DOC " & fname & " pageW=" & d.PageSetup.PageWidth & " pageH=" & d.PageSetup.PageHeight & " pages=" & d.Pages.Count
  For Each p In d.Pages
    pi = pi + 1
    i = 0
    For Each s In p.Shapes
      i = i + 1
      WScript.Echo "SHAPE" & vbTab & fname & vbTab & "page" & pi & vbTab & i & vbTab & s.Name & vbTab & s.ID & vbTab & s.Type & vbTab & s.Left & vbTab & s.Top & vbTab & s.Width & vbTab & s.Height
    Next
  Next
  pi = 0
  For Each p In d.MasterPages
    pi = pi + 1
    i = 0
    For Each s In p.Shapes
      i = i + 1
      WScript.Echo "SHAPE" & vbTab & fname & vbTab & "master" & pi & vbTab & i & vbTab & s.Name & vbTab & s.ID & vbTab & s.Type & vbTab & s.Left & vbTab & s.Top & vbTab & s.Width & vbTab & s.Height
    Next
  Next
End Sub

Sub SaveClose(d, name, fmt)
  Dim path
  path = outDir & "\" & prefix & "_" & name & ".pub"
  If fso.FileExists(path) Then fso.DeleteFile path
  DumpShapes d, prefix & "_" & name & ".pub"
  d.SaveAs path, fmt, False
  WScript.Echo "SAVED " & path & " fmt=" & fmt
End Sub

Sub SaveOnly(d, name, fmt)
  Dim path
  path = outDir & "\" & prefix & "_" & name & ".pub"
  If fso.FileExists(path) Then fso.DeleteFile path
  d.SaveAs path, fmt, False
  WScript.Echo "SAVED " & path & " fmt=" & fmt
End Sub

Dim d, s1, s2, s3, t1, t2, longText, k

' e01 blank
If Want("blank") Then
  Set d = NewDoc()
  SaveClose d, "blank", pbFilePublication
  d.Close
End If

' e02 one rectangle, 1in square at the page's top-left corner (ch.7 coordinate experiment)
If Want("rect") Then
  Set d = NewDoc()
  d.Pages(1).Shapes.AddShape msoShapeRectangle, 0, 0, 72, 72
  SaveClose d, "rect", pbFilePublication
  SaveOnly d, "rect_again", pbFilePublication
  SaveOnly d, "rect_p2000", pbFilePublisher2000
  SaveOnly d, "rect_p98", pbFilePublisher98
  d.Close
End If

' e03 same rectangle moved by (+72, +144) points
If Want("moved") Then
  Set d = NewDoc()
  d.Pages(1).Shapes.AddShape msoShapeRectangle, 72, 144, 72, 72
  SaveClose d, "rect_moved", pbFilePublication
  d.Close
End If

' e04 same rectangle resized to 144 x 36 at origin
If Want("resized") Then
  Set d = NewDoc()
  d.Pages(1).Shapes.AddShape msoShapeRectangle, 0, 0, 144, 36
  SaveClose d, "rect_resized", pbFilePublication
  d.Close
End If

' e05 two shapes: rectangle then oval
If Want("two") Then
  Set d = NewDoc()
  d.Pages(1).Shapes.AddShape msoShapeRectangle, 0, 0, 72, 72
  d.Pages(1).Shapes.AddShape msoShapeOval, 144, 72, 108, 36
  SaveClose d, "two_shapes", pbFilePublication
  d.Close
End If

' e06 two pages, same rectangle on page 1 and on page 2 (page 2 one offset +36)
If Want("twopages") Then
  Set d = NewDoc()
  d.Pages.Add 1, 1
  d.Pages(1).Shapes.AddShape msoShapeRectangle, 0, 0, 72, 72
  d.Pages(2).Shapes.AddShape msoShapeRectangle, 36, 36, 72, 72
  SaveClose d, "two_pages", pbFilePublication
  d.Close
End If

' e06b three pages, a rectangle on page 3 only
If Want("page3") Then
  Set d = NewDoc()
  d.Pages.Add 2, 1
  d.Pages(3).Shapes.AddShape msoShapeRectangle, 0, 0, 72, 72
  SaveClose d, "page3_only", pbFilePublication
  d.Close
End If

' e07 rectangle on the master page only
If Want("master") Then
  Set d = NewDoc()
  d.MasterPages(1).Shapes.AddShape msoShapeRectangle, 0, 0, 72, 72
  SaveClose d, "master_rect", pbFilePublication
  d.Close
End If

' e08 a picture
If Want("picture") Then
  Set d = NewDoc()
  d.Pages(1).Shapes.AddPicture pic, False, True, 0, 0, 72, 36
  SaveClose d, "picture", pbFilePublication
  SaveOnly d, "picture_p2000", pbFilePublisher2000
  d.Close
End If

' e09 a text box with text
If Want("textbox") Then
  Set d = NewDoc()
  Set t1 = d.Pages(1).Shapes.AddTextbox(pbTextOrientationHorizontal, 0, 0, 144, 72)
  t1.TextFrame.TextRange.Text = "Hello"
  SaveClose d, "textbox", pbFilePublication
  d.Close
End If

' e10 two linked text boxes with overflowing text
If Want("linked") Then
  Set d = NewDoc()
  Set t1 = d.Pages(1).Shapes.AddTextbox(pbTextOrientationHorizontal, 0, 0, 72, 36)
  Set t2 = d.Pages(1).Shapes.AddTextbox(pbTextOrientationHorizontal, 144, 144, 72, 36)
  longText = ""
  For k = 1 To 40
    longText = longText & "word" & k & " "
  Next
  t1.TextFrame.TextRange.Text = longText
  t1.TextFrame.NextLinkedTextFrame = t2.TextFrame
  SaveClose d, "linked_text", pbFilePublication
  d.Close
End If

' e10b the same two text boxes, not linked (control for e10)
If Want("unlinked") Then
  Set d = NewDoc()
  Set t1 = d.Pages(1).Shapes.AddTextbox(pbTextOrientationHorizontal, 0, 0, 72, 36)
  Set t2 = d.Pages(1).Shapes.AddTextbox(pbTextOrientationHorizontal, 144, 144, 72, 36)
  longText = ""
  For k = 1 To 40
    longText = longText & "word" & k & " "
  Next
  t1.TextFrame.TextRange.Text = longText
  SaveClose d, "unlinked_text", pbFilePublication
  d.Close
End If

' e11 a group of two rectangles
If Want("group") Then
  Set d = NewDoc()
  d.Pages(1).Shapes.AddShape msoShapeRectangle, 0, 0, 72, 72
  d.Pages(1).Shapes.AddShape msoShapeRectangle, 144, 144, 72, 72
  d.Pages(1).Shapes.Range(Array(1, 2)).Group
  SaveClose d, "group", pbFilePublication
  d.Close
End If

' e12 rectangle rotated 30 degrees
If Want("rotated") Then
  Set d = NewDoc()
  Set s1 = d.Pages(1).Shapes.AddShape(msoShapeRectangle, 0, 0, 72, 72)
  s1.Rotation = 30
  SaveClose d, "rect_rot30", pbFilePublication
  d.Close
End If

' e13 many shapes (10 rectangles) to grow the drawing
If Want("many") Then
  Set d = NewDoc()
  For k = 0 To 9
    d.Pages(1).Shapes.AddShape msoShapeRectangle, k * 36, k * 36, 36, 36
  Next
  SaveClose d, "ten_rects", pbFilePublication
  d.Close
End If

' e14 a second master page carrying a rectangle; page 1 keeps the default master
If Want("master2") Then
  Set d = NewDoc()
  d.MasterPages.Add False, "B", "Second master"
  WScript.Echo "masters=" & d.MasterPages.Count
  d.MasterPages(2).Shapes.AddShape msoShapeRectangle, 0, 0, 72, 72
  SaveClose d, "two_masters", pbFilePublication
  d.Close
End If

' e15 two different pictures (to see the delay stream with more than one BLIP)
' (the first 2016 run of e15 used the same picture twice and was overwritten by the rerun)
If Want("twopics") Then
  Set d = NewDoc()
  d.Pages(1).Shapes.AddPicture pic, False, True, 0, 0, 72, 36
  d.Pages(1).Shapes.AddPicture Replace(pic, ".bmp", "_b.bmp"), False, True, 144, 144, 36, 72
  SaveClose d, "two_pictures", pbFilePublication
  d.Close
End If

' e16 rectangle with a red fill (control for property changes, anchor unchanged)
If Want("filled") Then
  Set d = NewDoc()
  Set s1 = d.Pages(1).Shapes.AddShape(msoShapeRectangle, 0, 0, 72, 72)
  s1.Fill.ForeColor.RGB = RGB(255, 0, 0)
  SaveClose d, "rect_red", pbFilePublication
  d.Close
End If

WScript.Echo "DONE"
