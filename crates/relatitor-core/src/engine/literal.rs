//! Read inspector Cypher literals without evaluating a statement (#68).
//! Only explicit scalar values, lists of scalars, and named constructors
//! with literal arguments become parameters for the stage.

use crate::query::{ParamKind, parse_param};
use crate::result::{Point, Value};
use relate_parser::{Expr, ExprKind, LiteralValue, parser::parse_expression_str};

pub(crate) fn parse(text: &str) -> Result<Value, String> {
    let expr = parse_expression_str(text).map_err(|_| "Enter one Cypher literal.")?;
    if let ExprKind::List(items) = &expr.kind {
        return items
            .iter()
            .map(scalar)
            .collect::<Result<Vec<_>, _>>()
            .map(Value::List);
    }
    scalar(&expr)
}

fn scalar(expr: &Expr) -> Result<Value, String> {
    use LiteralValue::*;
    match &expr.kind {
        ExprKind::Literal(Bool(v)) => Ok(Value::Boolean(*v)),
        ExprKind::Literal(Integer(v)) => Ok(Value::Integer(*v)),
        ExprKind::Literal(Float(v)) if v.is_finite() => Ok(Value::Float(*v)),
        ExprKind::Literal(String(v)) => Ok(Value::String(v.clone())),
        ExprKind::Literal(Null) => {
            Err("Use Remove to remove a property. A list cannot contain null.".into())
        }
        ExprKind::Unary(unary) if matches!(unary.op, "+" | "-") => {
            let negative = unary.op == "-";
            match unary.expr.kind {
                ExprKind::Literal(Integer(i)) => if negative { i.checked_neg() } else { Some(i) }
                    .map(Value::Integer)
                    .ok_or_else(|| "Integer is out of range.".into()),
                ExprKind::Literal(Float(f)) if f.is_finite() => {
                    Ok(Value::Float(if negative { -f } else { f }))
                }
                _ => Err("Expected a number.".into()),
            }
        }
        ExprKind::FunctionCall(call) if !call.distinct && call.args.len() == 1 => {
            let name = call.name.with_str(str::to_ascii_lowercase);
            let arg = &call.args[0];
            if name == "point"
                && let ExprKind::Map(entries) = &arg.kind
            {
                return point(entries);
            }
            let ExprKind::Literal(String(text)) = &arg.kind else {
                return Err("Use a quoted literal argument.".into());
            };
            let kind = match name.as_str() {
                "date" => ParamKind::Date,
                "datetime" | "localdatetime" => ParamKind::Datetime,
                "time" | "localtime" => ParamKind::Time,
                "duration" => ParamKind::Duration,
                "uuid" => return text.parse().map(Value::Uuid),
                _ => return Err("Use a temporal, UUID or point literal.".into()),
            };
            let value = parse_param(kind, text).map_err(|e| e.to_string())?;
            if matches!(
                (name.as_str(), &value),
                ("localdatetime", Value::DateTime(_)) | ("localtime", Value::Time(_))
            ) {
                return Err("A local time cannot include a zone or offset.".into());
            }
            Ok(value)
        }
        _ => Err("Use a literal value. Expressions and queries are not accepted.".into()),
    }
}

pub(crate) fn geographic(
    latitude: f64,
    longitude: f64,
    height: Option<f64>,
) -> Result<Value, String> {
    if !(-90.0..=90.0).contains(&latitude) {
        return Err("Latitude must be between −90 and 90.".into());
    }
    if !(-180.0..=180.0).contains(&longitude) {
        return Err("Longitude must be between −180 and 180.".into());
    }
    Ok(Value::Point(Point {
        srid: if height.is_some() {
            Point::SRID_WGS84_3D
        } else {
            Point::SRID_WGS84
        },
        x: longitude,
        y: latitude,
        z: height,
    }))
}

fn point(entries: &[relate_parser::MapPair]) -> Result<Value, String> {
    let mut coords = std::collections::BTreeMap::new();
    for pair in entries {
        let value = match scalar(&pair.value)? {
            Value::Integer(v) => v as f64,
            Value::Float(v) => v,
            _ => return Err("Use numbers for the coordinates.".into()),
        };
        if coords.insert(pair.key.to_string(), value).is_some() {
            return Err("A coordinate appears twice.".into());
        }
    }
    let point = if coords.contains_key("latitude") || coords.contains_key("longitude") {
        let (Some(latitude), Some(longitude)) =
            (coords.remove("latitude"), coords.remove("longitude"))
        else {
            return Err("Enter latitude and longitude.".into());
        };
        geographic(latitude, longitude, coords.remove("height"))?
    } else if let (Some(x), Some(y)) = (coords.remove("x"), coords.remove("y")) {
        let z = coords.remove("z");
        Value::Point(Point {
            srid: if z.is_some() {
                Point::SRID_CARTESIAN_3D
            } else {
                Point::SRID_CARTESIAN
            },
            x,
            y,
            z,
        })
    } else {
        return Err("Use latitude and longitude, or x and y.".into());
    };
    if !coords.is_empty() {
        return Err("Unknown point coordinate.".into());
    }
    Ok(point)
}
