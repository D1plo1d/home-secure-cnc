#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Makes the STEP files that the tests read, with OpenCASCADE itself: `pip install cadquery-ocp`.

  python3 tools/step/make.py

- `holder.step`: one part of 60 × 40 × 12 mm, with a pocket, a hole and a rounded back edge.
- `pair.step`: an assembly in inches, of two named and coloured parts, one of them moved and turned.
"""
import math
from pathlib import Path

from OCP.BRepAlgoAPI import BRepAlgoAPI_Cut
from OCP.BRepBuilderAPI import BRepBuilderAPI_Transform
from OCP.BRepFilletAPI import BRepFilletAPI_MakeFillet
from OCP.BRepPrimAPI import BRepPrimAPI_MakeBox, BRepPrimAPI_MakeCylinder
from OCP.gp import gp_Ax1, gp_Ax2, gp_Dir, gp_Pnt, gp_Trsf, gp_Vec
from OCP.IFSelect import IFSelect_RetDone
from OCP.Interface import Interface_Static
from OCP.Quantity import Quantity_Color, Quantity_TOC_sRGB
from OCP.STEPCAFControl import STEPCAFControl_Writer
from OCP.TCollection import TCollection_ExtendedString
from OCP.TDataStd import TDataStd_Name
from OCP.TDocStd import TDocStd_Document
from OCP.TopAbs import TopAbs_EDGE
from OCP.TopExp import TopExp_Explorer
from OCP.TopLoc import TopLoc_Location
from OCP.TopoDS import TopoDS
from OCP.BRepAdaptor import BRepAdaptor_Curve
from OCP.XCAFDoc import XCAFDoc_ColorType, XCAFDoc_DocumentTool

HERE = Path(__file__).parent


def box(x, y, z, w, d, h):
    return BRepPrimAPI_MakeBox(gp_Pnt(x, y, z), w, d, h).Shape()


def cylinder(x, y, z, r, h):
    return BRepPrimAPI_MakeCylinder(gp_Ax2(gp_Pnt(x, y, z), gp_Dir(0, 0, 1)), r, h).Shape()


def cut(a, b):
    return BRepAlgoAPI_Cut(a, b).Shape()


def edges_where(shape, where):
    """The edges of a shape between two places that `where` says yes to."""
    edges, seen = TopExp_Explorer(shape, TopAbs_EDGE), []
    while edges.More():
        edge = TopoDS.Edge(edges.Current())
        edges.Next()
        curve = BRepAdaptor_Curve(edge)
        a, b = ((p.X(), p.Y(), p.Z()) for p in (curve.Value(curve.FirstParameter()), curve.Value(curve.LastParameter())))
        if where(a, b) and not any(edge.IsSame(other) for other in seen):
            seen.append(edge)
    return seen


def holder():
    body = box(0, 0, 0, 60, 40, 12)
    fillet = BRepFilletAPI_MakeFillet(body)
    for edge in edges_where(body, lambda *ends: all(abs(p[1] - 40) < 1e-6 and abs(p[2] - 12) < 1e-6 for p in ends)):
        fillet.Add(6, edge)
    return cut(cut(fillet.Shape(), box(8, 8, 6, 26, 20, 10)), cylinder(48, 18, -1, 5, 20))


def write(path, parts, unit="MM"):
    """Each part is `(name, shape, (r, g, b), gp_Trsf)`."""
    document = TDocStd_Document(TCollection_ExtendedString("XmlOcaf"))
    shapes, colours = XCAFDoc_DocumentTool.ShapeTool_s(document.Main()), XCAFDoc_DocumentTool.ColorTool_s(document.Main())
    top = shapes.NewShape() if len(parts) > 1 else None
    if top:
        TDataStd_Name.Set_s(top, TCollection_ExtendedString(path.stem))
    for name, shape, rgb, place in parts:
        label = shapes.AddShape(shape, False)
        TDataStd_Name.Set_s(label, TCollection_ExtendedString(name))
        colours.SetColor(label, Quantity_Color(*rgb, Quantity_TOC_sRGB), XCAFDoc_ColorType.XCAFDoc_ColorSurf)
        if top:
            TDataStd_Name.Set_s(shapes.AddComponent(top, label, TopLoc_Location(place)), TCollection_ExtendedString(name))
    shapes.UpdateAssemblies()
    writer = STEPCAFControl_Writer()
    Interface_Static.SetCVal_s("write.step.unit", unit)
    writer.SetNameMode(True)
    writer.SetColorMode(True)
    assert writer.Transfer(document)
    assert writer.Write(str(path)) == IFSelect_RetDone


if __name__ == "__main__":
    turned = gp_Trsf()
    turned.SetRotation(gp_Ax1(gp_Pnt(0, 0, 0), gp_Dir(0, 0, 1)), math.pi / 2)
    moved = gp_Trsf()
    moved.SetTranslation(gp_Vec(50, 0, 10))
    write(HERE / "holder.step", [("Holder", holder(), (0.5, 0.35, 0.2), gp_Trsf())])
    write(HERE / "pair.step", [("Base", box(0, 0, 0, 50, 30, 10), (0.1, 0.4, 0.8), gp_Trsf()), ("Peg", cylinder(10, 5, 0, 4, 20), (0.9, 0.2, 0.1), moved.Multiplied(turned))], "INCH")
