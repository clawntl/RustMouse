//! NavLib values, commands and icons as the page's JSON.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value as Json, json};
use tidy3dmouse_navlib::Value;
use tidy3dmouse_nl_proto::property::ValueType;
use tidy3dmouse_siapp::{Action, Image, ImageSource};

fn transpose(m: [f64; 16]) -> [f64; 16] {
    std::array::from_fn(|i| m[i % 4 * 4 + i / 4])
}

fn numbers<const N: usize>(v: &Json) -> Option<[f64; N]> {
    let list = v.as_array().filter(|a| a.len() == N)?;
    let list: Option<Vec<f64>> = list.iter().map(Json::as_f64).collect();
    list?.try_into().ok()
}

/// What the page says a property of type `ty` is. `None` for `null` and for
/// anything that does not fit.
pub fn from_json(ty: ValueType, v: &Json, row_major: bool) -> Option<Value> {
    Some(match ty {
        ValueType::Bool => Value::Bool(match v {
            Json::Bool(b) => *b,
            v => v.as_f64()? != 0.0,
        }),
        ValueType::Long => Value::Long(match v {
            Json::Bool(b) => (*b).into(),
            v => v.as_f64()? as i32,
        }),
        ValueType::Float | ValueType::Double => Value::Double(v.as_f64()?),
        ValueType::Point => Value::Point(numbers(v)?),
        ValueType::Vector => Value::Vector(numbers(v)?),
        ValueType::Matrix => {
            let m = numbers(v)?;
            Value::Matrix(if row_major { transpose(m) } else { m })
        }
        ValueType::Plane => Value::Plane(numbers(v)?),
        ValueType::Box => Value::Box(numbers(v)?),
        ValueType::Frustum => Value::Frustum(numbers(v)?),
        ValueType::String | ValueType::Cstr => Value::Str(v.as_str()?.to_owned()),
        _ => return None,
    })
}

/// A value for the page.
pub fn to_json(v: &Value, row_major: bool) -> Json {
    match v {
        Value::Bool(b) => json!(b),
        Value::Long(l) => json!(l),
        Value::Double(d) => json!(d),
        Value::Point(d) | Value::Vector(d) => json!(d),
        Value::Matrix(m) if row_major => json!(transpose(*m)),
        Value::Matrix(m) => json!(m),
        Value::Plane(d) => json!(d),
        Value::Box(d) | Value::Frustum(d) => json!(d),
        Value::Str(s) => json!(s),
    }
}

/// `commands.tree`: `{"nodes": [set, ...]}`, or a set by itself.
pub fn actions(tree: &Json) -> Vec<Action> {
    if tree.get("id").is_some() {
        return action(tree).into_iter().collect();
    }
    children(tree)
}

fn children(node: &Json) -> Vec<Action> {
    let list = node.get("nodes").and_then(Json::as_array);
    list.into_iter().flatten().filter_map(action).collect()
}

fn action(node: &Json) -> Option<Action> {
    let text = |name: &str| node.get(name).and_then(Json::as_str).map(str::to_owned);
    Some(Action {
        kind: node.get("type")?.as_u64()?.try_into().ok()?,
        id: text("id")?,
        label: text("label").unwrap_or_default(),
        description: text("description").filter(|d| !d.is_empty()),
        children: children(node),
    })
}

/// `images`. Only pictures the page sends itself (type 3): the other types
/// name files on this computer, which is not for web pages to do.
pub fn images(list: &Json) -> Vec<Image> {
    let image = |v: &Json| {
        let data = v.get("data")?.as_str()?;
        // Also as a data URL.
        let data = data.rsplit(',').next()?;
        Some(Image {
            id: v.get("id")?.as_str()?.to_owned(),
            source: ImageSource::Data {
                bytes: STANDARD.decode(data).ok().filter(|b| !b.is_empty())?,
                index: v
                    .get("index")
                    .and_then(Json::as_u64)
                    .and_then(|i| i.try_into().ok())
                    .unwrap_or(0),
            },
        })
    };
    let list = list.as_array();
    list.into_iter().flatten().filter_map(image).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values() {
        let m = json!([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 7, 8, 9, 1]);
        let Some(Value::Matrix(column)) = from_json(ValueType::Matrix, &m, false) else {
            panic!("no matrix");
        };
        assert_eq!(column[12..15], [7.0, 8.0, 9.0]);
        let row = to_json(&Value::Matrix(column), true);
        assert_eq!(row[3], json!(7.0));
        let back = from_json(ValueType::Matrix, &row, true);
        assert_eq!(back, Some(Value::Matrix(column)));

        assert_eq!(from_json(ValueType::Point, &Json::Null, false), None);
        assert_eq!(from_json(ValueType::Point, &json!([1, 2]), false), None);
        let timing = from_json(ValueType::Long, &json!(1), false);
        assert_eq!(timing, Some(Value::Long(1)));
        assert_eq!(to_json(&Value::Point([f64::NAN; 3]), false)[0], Json::Null);
    }

    /// As Onshape sends them (`onshape.wamp`, t=83408 and t=83664).
    #[test]
    fn commands_and_icons() {
        let tree = json!({"nodes": [{"id": "Sketch", "label": "Sketch", "type": 0, "nodes": [
            {"id": "Action_Id_Sketch", "label": "Commands", "type": 1, "nodes": [
                {"id": "extrude", "label": "Extrude", "type": 2, "description": ""}]}]}]});
        let sets = actions(&tree);
        assert_eq!(sets.len(), 1);
        let command = &sets[0].children[0].children[0];
        assert_eq!((command.kind, command.id.as_str()), (2, "extrude"));
        assert_eq!(command.description, None);

        let list = json!([
            {"id": "extrude", "type": 3, "index": 0, "data": "PHN2Zy8+"},
            {"id": "file", "type": 1, "index": 0, "file": "C:\\secret.png"},
            {"id": "broken", "type": 3, "index": 0, "data": "?"},
        ]);
        let icons = images(&list);
        assert_eq!(icons.len(), 1);
        let bytes = b"<svg/>".to_vec();
        assert_eq!(icons[0].source, ImageSource::Data { bytes, index: 0 });
    }
}
