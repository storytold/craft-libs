' Round-2 generator. Usage:
'   cscript //nologo gen_r2.vbs (new16|attach) <outdir> <prefix> <inputs2dir> [names]
' Prints: APP line, "LABEL <file> <label> <shapeID>" for every shape we make, "ERR"/"ok" for
' each feature attempt, "SAVED <path>".
Option Explicit
Dim mode, outDir, prefix, inDir, app, fso, d, s, s2, s3, onlyList, k, p, g, fname
mode = WScript.Arguments(0)
outDir = WScript.Arguments(1)
prefix = WScript.Arguments(2)
inDir = WScript.Arguments(3)
onlyList = ""
If WScript.Arguments.Count > 4 Then onlyList = "," & WScript.Arguments(4) & ","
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

Sub Lab(lbl, shp)
  WScript.Echo "LABEL" & vbTab & fname & vbTab & lbl & vbTab & shp.ID & vbTab & shp.Left & vbTab & shp.Top & vbTab & shp.Width & vbTab & shp.Height
End Sub

Sub Start(name)
  fname = prefix & "_" & name & ".pub"
  WScript.Echo "== " & fname
  Set d = app.NewDocument()
End Sub

Sub SaveIt()
  Dim path
  path = outDir & "\" & fname
  If fso.FileExists(path) Then fso.DeleteFile path
  d.SaveAs path, 1, False
  WScript.Echo "SAVED " & path & " pages=" & d.Pages.Count
  d.Close
End Sub

Sub OnePic(name, file)
  Start name
  Set s = Nothing
  Set s = d.Pages(1).Shapes.AddPicture(inDir & "\" & file, False, True, 36, 36)
  Chk "AddPicture " & file
  If Not s Is Nothing Then Lab name, s
  SaveIt
End Sub

On Error Resume Next

' ---------- R1 pictures ----------
If Want("pics") Then
  OnePic "pic_png", "r2_png.png"
  OnePic "pic_jpg", "r2_jpg.jpg"
  OnePic "pic_gif", "r2_gif.gif"
  OnePic "pic_bmp24", "r2_bmp24.bmp"
  OnePic "pic_bmp8", "r2_bmp8.bmp"
  OnePic "pic_tif", "r2_tif.tif"
  OnePic "pic_emf", "r2_emf.emf"
  OnePic "pic_wmf", "r2_wmf.wmf"
  OnePic "pic_large", "r2_large.jpg"

  Start "pic_cropped"
  Set s = d.Pages(1).Shapes.AddPicture(inDir & "\r2_png.png", False, True, 36, 36, 144, 72)
  s.PictureFormat.CropLeft = 18
  Chk "CropLeft"
  s.PictureFormat.CropBottom = 9
  Chk "CropBottom"
  Lab "cropped", s
  SaveIt

  Start "pic_grey"
  Set s = d.Pages(1).Shapes.AddPicture(inDir & "\r2_png.png", False, True, 36, 36, 144, 72)
  s.PictureFormat.ColorType = 2
  Chk "ColorType=msoPictureGrayscale"
  Lab "greyscale", s
  SaveIt

  Start "pic_recolor"
  Set s = d.Pages(1).Shapes.AddPicture(inDir & "\r2_png.png", False, True, 36, 36, 144, 72)
  s.PictureFormat.Recolor RGB(0, 128, 0), True
  Chk "Recolor"
  Lab "recoloured", s
  SaveIt

  Start "pic_deleted"
  Set s = d.Pages(1).Shapes.AddPicture(inDir & "\r2_png.png", False, True, 36, 36)
  Lab "deleted-later", s
  Set s2 = d.Pages(1).Shapes.AddPicture(inDir & "\r2_jpg.jpg", False, True, 200, 200)
  Lab "kept", s2
  s.Delete
  Chk "Delete first picture"
  SaveIt
End If

' ---------- R2/R3 properties ----------
If Want("props") Then
  Start "props"
  Set p = d.Pages(1)
  Set s = p.Shapes.AddShape(1, 10, 10, 60, 40): s.Fill.ForeColor.RGB = RGB(200, 0, 0): Chk "solid": Lab "solid", s
  Set s = p.Shapes.AddShape(1, 80, 10, 60, 40): s.Fill.TwoColorGradient 1, 1: Chk "gradient linear": Lab "grad_linear", s
  Set s = p.Shapes.AddShape(1, 150, 10, 60, 40): s.Fill.TwoColorGradient 7, 1: Chk "gradient from centre": Lab "grad_radial", s
  Set s = p.Shapes.AddShape(1, 220, 10, 60, 40): s.Fill.Patterned 5: Chk "pattern": Lab "pattern", s
  Set s = p.Shapes.AddShape(1, 290, 10, 60, 40): s.Fill.PresetTextured 1: Chk "texture": Lab "texture", s
  Set s = p.Shapes.AddShape(1, 360, 10, 60, 40): s.Fill.UserPicture inDir & "\r2_png.png": Chk "picture fill": Lab "picfill", s
  Set s = p.Shapes.AddShape(1, 430, 10, 60, 40): s.Fill.ForeColor.RGB = RGB(0, 0, 200): s.Fill.Transparency = 0.5: Chk "transparency": Lab "transp", s
  Set s = p.Shapes.AddShape(1, 10, 70, 60, 40): s.Line.Weight = 6: Chk "line weight": Lab "lineweight", s
  Set s = p.Shapes.AddShape(1, 80, 70, 60, 40): s.Line.DashStyle = 4: Chk "dash": Lab "dash", s
  Set s = p.Shapes.AddShape(1, 150, 70, 60, 40): s.Line.Weight = 6: s.Line.Style = 3: Chk "compound": Lab "compound", s
  Set s = p.Shapes.AddLine(220, 70, 280, 110): s.Line.BeginArrowheadStyle = 2: s.Line.EndArrowheadStyle = 3: Chk "arrows": Lab "arrows", s
  Set s = p.Shapes.AddShape(1, 290, 70, 60, 40): s.Shadow.Visible = True: s.Shadow.OffsetX = 4: s.Shadow.OffsetY = 4: Chk "shadow": Lab "shadow", s
  Set s = p.Shapes.AddShape(1, 360, 70, 60, 40): s.ThreeD.Visible = True: s.ThreeD.Depth = 20: Chk "3-D": Lab "threed", s
  Set s = p.Shapes.AddShape(1, 430, 70, 60, 40): s.Rotation = 45: s.Flip 0: Chk "rot45+flipH": Lab "rotflip", s
  Set g = p.Shapes.BuildFreeform(0, 10, 140)
  g.AddNodes 0, 0, 70, 140
  g.AddNodes 1, 0, 90, 150, 60, 190, 40, 170
  g.AddNodes 0, 0, 10, 140
  Set s = g.ConvertToShape: Chk "freeform": Lab "freeform", s
  Set s = p.Shapes.AddShape(5, 80, 140, 60, 40): s.Adjustments(1) = 0.3: Chk "roundrect adj": Lab "roundrect", s
  Set s = p.Shapes.AddShape(92, 150, 140, 60, 40): s.Adjustments(1) = 0.2: Chk "star adj": Lab "star", s
  Set s = p.Shapes.AddTextEffect(0, "Art", "Arial", 36, False, False, 220, 140): Chk "wordart": Lab "wordart", s
  Set s = p.Shapes.AddTable(2, 2, 290, 140, 120, 60): Chk "table": Lab "table", s
  Set s = p.Shapes.AddPicture(inDir & "\r2_png.png", False, True, 430, 140, 72, 36)
  s.PictureFormat.CropLeft = 9: s.Line.Visible = True: s.Line.Weight = 3: Chk "picture crop+border": Lab "pic_crop_border", s
  Set s = p.Shapes.AddShape(1, 10, 220, 144, 72)
  s.BorderArt.Set d.BorderArts(1).Name: Chk "BorderArt " & d.BorderArts(1).Name: Lab "borderart", s
  Set s = p.Shapes.AddTextbox(1, 170, 220, 100, 40): s.TextFrame.TextRange.Text = "Text": Chk "textbox": Lab "textbox", s
  Set s2 = p.Shapes.AddShape(1, 300, 220, 40, 40): Lab "conn_a", s2
  Set s3 = p.Shapes.AddShape(1, 400, 260, 40, 40): Lab "conn_b", s3
  Set s = p.Shapes.AddConnector(1, 0, 0, 10, 10)
  s.ConnectorFormat.BeginConnect s2, 1
  s.ConnectorFormat.EndConnect s3, 1: Chk "connector": Lab "connector", s
  Set s = p.Shapes.AddConnector(2, 0, 0, 10, 10)
  s.ConnectorFormat.BeginConnect s2, 3
  s.ConnectorFormat.EndConnect s3, 2: Chk "elbow connector": Lab "connector_elbow", s
  Set s = p.Shapes.AddShape(1, 10, 320, 60, 40): s.Line.Visible = False: s.Fill.Visible = False: Chk "no line no fill": Lab "nolinefill", s
  SaveIt
End If

' ---------- R4 groups ----------
If Want("groups") Then
  Start "group_nested3"
  Set p = d.Pages(1)
  p.Shapes.AddShape 1, 0, 0, 36, 36
  p.Shapes.AddShape 1, 72, 72, 36, 36
  Set s = p.Shapes.Range(Array(1, 2)).Group: Lab "inner", s
  p.Shapes.AddShape 9, 144, 0, 36, 36
  Set s = p.Shapes.Range(Array(1, 2)).Group: Lab "middle", s
  p.Shapes.AddShape 1, 216, 216, 72, 36
  Set s = p.Shapes.Range(Array(1, 2)).Group: Chk "nested 3": Lab "outer", s
  SaveIt

  Start "group_moved"
  Set p = d.Pages(1)
  p.Shapes.AddShape 1, 0, 0, 72, 72
  p.Shapes.AddShape 1, 144, 144, 72, 72
  Set s = p.Shapes.Range(Array(1, 2)).Group
  s.Left = 100: s.Top = 50: s.Width = 108: s.Height = 324: Chk "group move/resize": Lab "group", s
  SaveIt

  Start "group_master"
  Set p = d.MasterPages(1)
  p.Shapes.AddShape 1, 0, 0, 72, 72
  p.Shapes.AddShape 1, 144, 144, 72, 72
  Set s = p.Shapes.Range(Array(1, 2)).Group: Chk "group on master": Lab "group", s
  SaveIt

  Start "group_page2"
  d.Pages.Add 1, 1
  Set p = d.Pages(2)
  p.Shapes.AddShape 1, 0, 0, 72, 72
  p.Shapes.AddShape 1, 144, 144, 72, 72
  Set s = p.Shapes.Range(Array(1, 2)).Group: Chk "group on page 2": Lab "group", s
  SaveIt
End If

' ---------- R5 big document ----------
If Want("big") Then
  Start "big"
  d.Pages.Add 49, 1
  Chk "50 pages"
  For k = 1 To 50
    Set p = d.Pages(k)
    Dim j
    For j = 0 To 9
      Set s = p.Shapes.AddShape(1 + (j Mod 3) * 4, 20 + j * 50, 20 + j * 30, 40, 30)
    Next
    If k <= 30 Then
      Set s = p.Shapes.AddPicture(inDir & "\dist_" & Right("0" & (k - 1), 2) & ".png", False, True, 20, 500, 72, 72)
    End If
  Next
  Chk "500 shapes + 30 pictures"
  ' a 3-level group on page 1
  Set p = d.Pages(1)
  Set s = p.Shapes.Range(Array(1, 2)).Group
  Set s = p.Shapes.Range(Array(1, 2)).Group
  Set s = p.Shapes.Range(Array(1, 2)).Group
  Chk "nested groups on page 1"
  SaveIt
End If

' ---------- R6b drawing count probes ----------
If Want("dgcount") Then
  Start "email_pub"
  d.Pages(1).Shapes.AddShape 1, 0, 0, 72, 72
  d.ConvertPublicationType 3
  Chk "ConvertPublicationType 3"
  WScript.Echo "  PublicationType=" & d.PublicationType
  SaveIt
End If

WScript.Echo "DONE"
