//! The documents the worker serves that `stac-server` does not: the OpenAPI definition and the
//! queryables of a collection filter. The landing page, conformance, links and paging come from
//! `stac-server`.

use serde_json::json;

/// ponytail: paths only, no response schemas; add them if a client generator needs them.
pub fn openapi(base: &str) -> String {
    let get = |summary: &str| json!({"get": {"summary": summary, "responses": {"200": {"description": "OK"}}}});
    json!({
        "openapi": "3.0.3",
        "info": {"title": "Source Cooperative catalog search", "version": "1.0.0"},
        "servers": [{"url": base}],
        "paths": {
            "/": get("Landing page"),
            "/conformance": get("Conformance classes"),
            "/collections": get("Search collections"),
            "/collections/{collectionId}": get("One collection"),
            "/collection-queryables": get("Queryables"),
        },
    })
    .to_string()
}

pub fn queryables(base: &str) -> String {
    let text = json!({"type": "string"});
    let int = json!({"type": "integer"});
    json!({
        "$schema": "https://json-schema.org/draft/2019-09/schema",
        "$id": format!("{base}/collection-queryables"),
        "type": "object",
        "title": "Queryables for Source Cooperative collections",
        "properties": {
            "id": text, "title": text, "description": text, "license": text,
            "account_id": text, "product_id": text, "data_mode": text,
            "featured": {"type": "boolean"},
            "total_bytes": int, "object_count": int,
            "created": {"type": "string", "format": "date-time"},
            "updated": {"type": "string", "format": "date-time"},
            "keywords": {"type": "array", "items": {"type": "string"}},
            "geometry": {"$ref": "https://geojson.org/schema/Geometry.json"},
            "datetime": {"$ref": "https://schema.stacspec.org/v1.0.0/item-spec/json-schema/datetime.json#/properties/datetime"},
        },
        "additionalProperties": false,
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cql;
    use serde_json::Value;

    #[test]
    fn queryables_match_what_the_translator_accepts() {
        let v: Value = serde_json::from_str(&queryables("http://x")).unwrap();
        let mut documented: Vec<_> = v["properties"].as_object().unwrap().keys().cloned().collect();
        let mut accepted: Vec<_> = cql::names().map(str::to_owned).collect();
        documented.sort();
        accepted.sort();
        assert_eq!(documented, accepted);
    }
}
