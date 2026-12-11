use super::script::*;

#[tokio::test]
async fn editor_queries_keep_all_rows_by_default_and_respect_explicit_sql_limits()
-> anyhow::Result<()> {
    let mut db = super::Databases::default();
    let connection = tomato_core::Connection::new("SQLITE");
    let query = "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<10001) SELECT n FROM seq";
    let sql = format!("{query};\n{query} LIMIT 3;");
    let result = db.script(&connection, sql.clone(), Mode::Run).await?;
    assert_eq!(result.source, sql);
    let rows = result
        .row_results()
        .map(|(_, statement)| &result.results[statement.result.unwrap()])
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].row_count(), 10_001);
    assert_eq!(rows[0].rows.len(), 10_001);
    assert!(!rows[0].truncated);
    assert_eq!(rows[1].rows.len(), 3);
    assert!(!rows[1].truncated);
    Ok(())
}

#[test]
fn sql_script_information_matches_the_original_java_textarea() {
    let golden: serde_json::Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/sql-types/information.json"
    ))
    .unwrap();
    for case in golden.as_array().unwrap() {
        let mut script = Script {
            elapsed_ms: case["time"].as_u64().unwrap(),
            ..Default::default()
        };
        for item in case["statements"].as_array().unwrap() {
            let start = script.source.len();
            script.source.push_str(item["sql"].as_str().unwrap());
            let end = script.source.len();
            script.source.push_str(";\n");
            let success = item["success"].as_bool().unwrap();
            if success {
                script.success_count += 1;
            } else {
                script.fail_count += 1;
            }
            script.statements.push(Statement {
                range: start..end,
                select: false,
                source_table: None,
                elapsed_ms: item["time"].as_u64().unwrap(),
                success,
                error: Some(item["error"].as_str().unwrap().into()),
                result: None,
                has_result_set: item["rowset"].as_bool().unwrap(),
                row_count: item["rows"].as_u64().unwrap(),
                affected: item["affected"].as_u64(),
                truncated: false,
                editing: None,
                edit_error: None,
            });
        }
        assert_eq!(script.info(), case["text"].as_str().unwrap());
        assert_eq!(case["wrap"], true);
        assert_eq!(case["editable"], false);
    }
}
