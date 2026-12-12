# craft-conic

Exact plane conics for drawing apps: the intersections of lines, circles and ellipses with
ellipses, and the closest point on an ellipse or elliptical arc, without tessellating the curves.

- `Conic`: the implicit conic `a·x² + b·xy + c·y² + d·x + e·y + f = 0`, from an ellipse, a circle
  (`None` when its world-coordinate equation cannot hold the radius) or a pair of lines; its determinant and discriminant; pencil members (`add_scaled`); and the
  ellipse a conic describes (`to_ellipse`).
- `line_ellipse`, `circle_ellipse`, `ellipse_ellipse`: the common points, with the parameter of
  each point on both curves; `ellipse_arcs` and `on_ellipse_arc` keep the points on elliptical
  arcs. Coincident ellipses give no points.
- `ellipse_closest_param`, `ellipse_arc_closest_param` and `Ellipse::closest`: the nearest point
  on a full ellipse, or on an arc, where the nearest point can be an interior foot of a normal or
  an end.
- `Vec2` and `Ellipse` (centre, major semi-axis vector, minor-to-major ratio and a
  counter-clockwise parameter sweep, as in DXF): apps convert their own types at the call.

No dependencies. Nothing panics: non-finite or degenerate input gives no points or `None`, and
what an app draws or snaps to for a degenerate ellipse stays the app's choice.

## How

Intersections are solved after the affine map that takes one ellipse to the unit circle. This is a
conditioning step: the unit circle's equation is exact, a line keeps its parameter, the ellipse
parameter is the polar angle, and the other conic is rescaled to a largest coefficient of 1 before
solving. It is not a promise about every coefficient: before that rescaling the other conic's
constant can be large (two curves 1e7 apart give about 1e14), and `Conic::from_circle` builds its
equation in world coordinates, so it refuses a circle whose radius that equation cannot hold.

Two conics are intersected through their pencil `Q1 + λ·Q2`. The values of λ that make the
determinant zero (a cubic) give degenerate members, pairs of lines through the common points. Each
is split into its two lines, which are intersected with the unit circle; the candidates are
polished by Newton's method on both equations and kept only when both residuals are small.

The closest point on a full ellipse comes from a bisection on the monotone function of the
distance problem, solved for `u = s + 1` so it keeps full precision for points very close to the
major axis. On an arc whose global nearest point is off the arc, the candidates are the arc ends
and the other feet of the normals, which are the arc's intersections with the Apollonius
hyperbola, found with the same pencil routine.

## Provenance

Written for CADCraft ([storytold/cadcraft#1754](https://github.com/storytold/cadcraft/pull/1754))
and moved here so other drawing apps can share it. The conic representation and the pencil of
conics come from the contributor's own Pascal CAD unit (`CAD_Conics`, pencil-of-conics ellipse
constructions), contributed under this repository's licence. The intersection, line-pair splitting
and closest-point algorithms were written from the published mathematics:

- the degenerate conic split by the adjugate and a cross-product matrix: J. Richter-Gebert,
  *Perspectives on Projective Geometry*, Springer 2011, §11.3;
- the closest point on an ellipse: D. Eberly, *Distance from a Point to an Ellipse, an Ellipsoid,
  or a Hyperellipsoid*, Geometric Tools, 2013.

No GPL, LGPL or AGPL code was read or used.
