use serde_json::Value;

#[test]
fn json_objects_are_byte_sorted_independent_of_input_order() {
    let expected = r#"{"a":[3,1,2],"z":{"a":1,"b":2,"é":3},"é":4}"#;
    for input in [
        r#"{"é":4,"z":{"é":3,"b":2,"a":1},"a":[3,1,2]}"#,
        r#"{"z":{"b":2,"a":1,"é":3},"a":[3,1,2],"é":4}"#,
    ] {
        let value: Value = serde_json::from_str(input).unwrap();
        let keys = |object: &Value| {
            object
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(keys(&value), ["a", "z", "é"]);
        assert_eq!(keys(&value["z"]), ["a", "b", "é"]);
        assert_eq!(value["a"], serde_json::json!([3, 1, 2]));
        assert_eq!(serde_json::to_vec(&value).unwrap(), expected.as_bytes());
    }
}
