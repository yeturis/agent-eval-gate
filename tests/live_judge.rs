use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    thread,
};

use agent_eval_gate::{CalibrationCase, Judge, Status, Trace, calibrate, judge::HttpJudge};
use serde_json::{Value, json};

fn response(stream: &mut TcpStream, body: Value) {
    let body = body.to_string();
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
}

fn server(count: usize, openai: bool) -> (String, thread::JoinHandle<Vec<Value>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let handle = thread::spawn(move || {
        let mut requests = Vec::new();
        for _ in 0..count {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(10)))
                .unwrap();
            let mut buffer = Vec::new();
            let mut byte = [0];
            while !buffer.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).unwrap();
                buffer.push(byte[0]);
            }
            let headers = String::from_utf8(buffer).unwrap();
            let length = headers
                .lines()
                .find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    if key.eq_ignore_ascii_case("content-length") {
                        value.trim().parse::<usize>().ok()
                    } else {
                        None
                    }
                })
                .unwrap();
            let mut body = vec![0; length];
            stream.read_exact(&mut body).unwrap();
            let request: Value = serde_json::from_slice(&body).unwrap();
            let status = if request["case_id"] == "wrong" {
                "fail"
            } else {
                "pass"
            };
            let verdict = json!({"status":status,"confidence":0.95});
            if openai {
                response(
                    &mut stream,
                    json!({"choices":[{"message":{"content":verdict.to_string()}}]}),
                );
            } else {
                response(&mut stream, verdict);
            }
            requests.push(request);
        }
        requests
    });
    (url, handle)
}

fn trace() -> Trace {
    Trace {
        calls: vec![],
        output: Default::default(),
        evidence: Default::default(),
    }
}

#[test]
fn live_http_judge_sends_model_rubric_and_trace_and_parses_direct_response() {
    let (url, handle) = server(1, false);
    let mut judge = HttpJudge::new(&url, None, "judge-v1", "rubric-v1").unwrap();
    let result = judge.evaluate("case-1", "check it", &trace()).unwrap();
    assert_eq!(result.status, Status::Pass);
    assert_eq!(result.confidence, 0.95);
    let requests = handle.join().unwrap();
    assert_eq!(requests[0]["model"], "judge-v1");
    assert_eq!(requests[0]["rubric_version"], "rubric-v1");
    assert_eq!(requests[0]["case_id"], "case-1");
}

#[test]
fn live_openai_compatible_judge_measures_calibration_on_labeled_cases() {
    let (url, handle) = server(3, true);
    let mut judge = HttpJudge::new(&url, None, "judge-v1", "rubric-v1").unwrap();
    let cases: Vec<_> = ["one", "two", "wrong"]
        .iter()
        .map(|id| CalibrationCase {
            id: id.to_string(),
            rubric: "check it".into(),
            trace: trace(),
            expected: Status::Pass,
        })
        .collect();
    let calibration = calibrate(&mut judge, "judge-v1", "rubric-v1", &cases).unwrap();
    assert_eq!(calibration.samples, 3);
    assert_eq!(calibration.agreement, 2.0 / 3.0);
    assert_eq!(handle.join().unwrap().len(), 3);
}
