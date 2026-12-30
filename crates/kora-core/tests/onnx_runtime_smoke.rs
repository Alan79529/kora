#![cfg(feature = "onnx")]
//! Smoke test verifying dynamic loading and numerical inference of a real
//! `onnxruntime.dll` through `kora_core::OnnxEmbedder` using a tiny synthetic
//! opset-13 ONNX model (< 1 KB) built in pure Rust with zero external weights.

use kora_core::{Embedder, OnnxEmbedder, OnnxModelConfig};
use std::path::PathBuf;
use tempfile::TempDir;

const DIM: usize = 8;
const MAX_SYNTHETIC_BYTES: usize = 50_000;
const MIN_WINDOWS_ORT_DLL_BYTES: u64 = 1_048_576;

const PROTO_FLOAT: i64 = 1;
const PROTO_INT64: i64 = 7;
const ATTR_INT: i64 = 2;

fn push_varint(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
}

fn push_tag(out: &mut Vec<u8>, field: u32, wire_type: u8) {
    push_varint(out, ((field as u64) << 3) | (wire_type as u64));
}

fn push_int_field(out: &mut Vec<u8>, field: u32, value: i64) {
    push_tag(out, field, 0);
    push_varint(out, value as u64);
}

fn push_bytes_field(out: &mut Vec<u8>, field: u32, bytes: &[u8]) {
    push_tag(out, field, 2);
    push_varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

fn push_string_field(out: &mut Vec<u8>, field: u32, text: &str) {
    push_bytes_field(out, field, text.as_bytes());
}

fn encode_dim_param(param: &str) -> Vec<u8> {
    let mut dim = Vec::new();
    push_string_field(&mut dim, 2, param);
    dim
}

fn encode_dim_value(value: i64) -> Vec<u8> {
    let mut dim = Vec::new();
    push_int_field(&mut dim, 1, value);
    dim
}

fn encode_value_info(name: &str, elem_type: i64, dims: &[Vec<u8>]) -> Vec<u8> {
    let mut shape = Vec::new();
    for dim in dims {
        push_bytes_field(&mut shape, 1, dim);
    }
    let mut tensor_type = Vec::new();
    push_int_field(&mut tensor_type, 1, elem_type);
    push_bytes_field(&mut tensor_type, 2, &shape);

    let mut type_proto = Vec::new();
    push_bytes_field(&mut type_proto, 1, &tensor_type);

    let mut info = Vec::new();
    push_string_field(&mut info, 1, name);
    push_bytes_field(&mut info, 2, &type_proto);
    info
}

fn encode_tensor(name: &str, data_type: i64, dims: &[i64], raw_data: &[u8]) -> Vec<u8> {
    let mut tensor = Vec::new();
    for &dim in dims {
        push_int_field(&mut tensor, 1, dim);
    }
    push_int_field(&mut tensor, 2, data_type);
    push_string_field(&mut tensor, 8, name);
    push_bytes_field(&mut tensor, 9, raw_data);
    tensor
}

fn encode_int_attr(name: &str, value: i64) -> Vec<u8> {
    let mut attr = Vec::new();
    push_string_field(&mut attr, 1, name);
    push_int_field(&mut attr, 3, value);
    push_int_field(&mut attr, 20, ATTR_INT);
    attr
}

fn encode_node(
    name: &str,
    op_type: &str,
    inputs: &[&str],
    outputs: &[&str],
    attrs: &[Vec<u8>],
) -> Vec<u8> {
    let mut node = Vec::new();
    for input in inputs {
        push_string_field(&mut node, 1, input);
    }
    for output in outputs {
        push_string_field(&mut node, 2, output);
    }
    push_string_field(&mut node, 3, name);
    push_string_field(&mut node, 4, op_type);
    for attr in attrs {
        push_bytes_field(&mut node, 5, attr);
    }
    node
}

fn encode_opset_import(domain: &str, version: i64) -> Vec<u8> {
    let mut opset = Vec::new();
    push_string_field(&mut opset, 1, domain);
    push_int_field(&mut opset, 2, version);
    opset
}

fn f32_le_bytes(values: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(values.len() * 4);
    for &value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

/// Builds a compact opset-13 ONNX model:
///   sum_i64 = Add(input_ids, attention_mask)
///   sum_f32 = Cast(sum_i64, FLOAT)
///   pooled  = ReduceSum(sum_f32, [1], keepdims=1)
///   scaled  = Mul(pooled, [1..=8])
///   out     = Add(scaled, [1, 0, 0, 0, 0, 0, 0, 0])
fn build_synthetic_onnx_model() -> Vec<u8> {
    let axes_bytes = 1i64.to_le_bytes();
    let weights_bytes = f32_le_bytes(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0]);
    let bias_bytes = f32_le_bytes(&[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);

    let mut graph = Vec::new();
    push_bytes_field(
        &mut graph,
        1,
        &encode_node(
            "add_ids_mask",
            "Add",
            &["input_ids", "attention_mask"],
            &["sum_i64"],
            &[],
        ),
    );
    push_bytes_field(
        &mut graph,
        1,
        &encode_node(
            "cast_to_float",
            "Cast",
            &["sum_i64"],
            &["sum_f32"],
            &[encode_int_attr("to", PROTO_FLOAT)],
        ),
    );
    push_bytes_field(
        &mut graph,
        1,
        &encode_node(
            "reduce_seq",
            "ReduceSum",
            &["sum_f32", "reduce_axes"],
            &["pooled"],
            &[encode_int_attr("keepdims", 1)],
        ),
    );
    push_bytes_field(
        &mut graph,
        1,
        &encode_node(
            "scale_proj",
            "Mul",
            &["pooled", "proj_weights"],
            &["scaled"],
            &[],
        ),
    );
    push_bytes_field(
        &mut graph,
        1,
        &encode_node(
            "add_bias",
            "Add",
            &["scaled", "bias"],
            &["embeddings"],
            &[],
        ),
    );
    push_string_field(&mut graph, 2, "kora_ort_smoke");
    push_bytes_field(
        &mut graph,
        5,
        &encode_tensor("reduce_axes", PROTO_INT64, &[1], &axes_bytes),
    );
    push_bytes_field(
        &mut graph,
        5,
        &encode_tensor("proj_weights", PROTO_FLOAT, &[1, DIM as i64], &weights_bytes),
    );
    push_bytes_field(
        &mut graph,
        5,
        &encode_tensor("bias", PROTO_FLOAT, &[1, DIM as i64], &bias_bytes),
    );
    push_bytes_field(
        &mut graph,
        11,
        &encode_value_info(
            "input_ids",
            PROTO_INT64,
            &[encode_dim_param("batch"), encode_dim_param("seq")],
        ),
    );
    push_bytes_field(
        &mut graph,
        11,
        &encode_value_info(
            "attention_mask",
            PROTO_INT64,
            &[encode_dim_param("batch"), encode_dim_param("seq")],
        ),
    );
    push_bytes_field(
        &mut graph,
        12,
        &encode_value_info(
            "embeddings",
            PROTO_FLOAT,
            &[encode_dim_param("batch"), encode_dim_value(DIM as i64)],
        ),
    );

    let mut model = Vec::new();
    push_int_field(&mut model, 1, 7);
    push_string_field(&mut model, 2, "kora-smoke");
    push_bytes_field(&mut model, 7, &graph);
    push_bytes_field(&mut model, 8, &encode_opset_import("", 13));
    model
}

fn expected_normalized_vec(token_ids: &[i64]) -> Vec<f32> {
    let sum = token_ids.iter().map(|id| *id + 1).sum::<i64>() as f32;
    let mut vec: Vec<f32> = (0..DIM)
        .map(|d| sum * (d as f32 + 1.0) + if d == 0 { 1.0 } else { 0.0 })
        .collect();
    let norm = vec.iter().map(|v| v * v).sum::<f32>().sqrt();
    for v in &mut vec {
        *v /= norm;
    }
    vec
}

fn max_abs_diff(actual: &[f32], expected: &[f32]) -> f32 {
    assert_eq!(actual.len(), expected.len(), "vector dimension mismatch");
    actual
        .iter()
        .zip(expected.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max)
}

#[test]
fn synthetic_onnx_model_builder_is_compact_and_well_formed() {
    let bytes = build_synthetic_onnx_model();
    assert!(!bytes.is_empty(), "synthetic model must be non-empty");
    assert!(
        bytes.len() < MAX_SYNTHETIC_BYTES,
        "synthetic model exceeded {MAX_SYNTHETIC_BYTES} bytes: {}",
        bytes.len()
    );
    let contains = |needle: &str| {
        bytes
            .windows(needle.len())
            .any(|window| window == needle.as_bytes())
    };
    for marker in [
        "input_ids",
        "attention_mask",
        "embeddings",
        "ReduceSum",
        "proj_weights",
        "reduce_axes",
    ] {
        assert!(contains(marker), "missing ONNX marker {marker}");
    }

    let hello = expected_normalized_vec(&[1, 4, 2]);
    let pair = expected_normalized_vec(&[1, 5, 6, 2]);
    let hello_norm = hello.iter().map(|v| v * v).sum::<f32>().sqrt();
    assert!((hello_norm - 1.0).abs() < 1e-5, "norm={hello_norm}");
    assert!(
        (hello[0] - pair[0]).abs() > 1e-3,
        "expected distinct normalized embeddings for different token sums"
    );
}

#[test]
#[ignore = "requires real onnxruntime.dll via ORT_DYLIB_PATH"]
fn real_onnxruntime_dll_loads_and_matches_expected_output() {
    let dll_env = std::env::var("ORT_DYLIB_PATH")
        .expect("ORT_DYLIB_PATH must point to the real onnxruntime shared library");
    assert!(!dll_env.trim().is_empty(), "ORT_DYLIB_PATH must not be empty");
    let dll_path = PathBuf::from(&dll_env);
    let meta = std::fs::metadata(&dll_path)
        .unwrap_or_else(|err| panic!("failed to stat ORT_DYLIB_PATH {}: {err}", dll_path.display()));
    assert!(meta.is_file(), "ORT_DYLIB_PATH is not a file: {}", dll_path.display());

    if cfg!(target_os = "windows") {
        let bytes = std::fs::read(&dll_path).expect("read onnxruntime.dll");
        assert!(
            meta.len() >= MIN_WINDOWS_ORT_DLL_BYTES,
            "onnxruntime.dll too small: {} bytes (< {MIN_WINDOWS_ORT_DLL_BYTES})",
            meta.len()
        );
        assert!(
            bytes.starts_with(b"MZ"),
            "onnxruntime.dll missing PE MZ header: {}",
            dll_path.display()
        );
    }

    let dir = TempDir::new().expect("create temp model dir");
    std::fs::write(dir.path().join("model.onnx"), build_synthetic_onnx_model())
        .expect("write model.onnx");
    std::fs::write(
        dir.path().join("vocab.txt"),
        "[PAD]\n[CLS]\n[SEP]\n[UNK]\nhello\nkora\nworld\n",
    )
    .expect("write vocab.txt");
    std::fs::write(
        dir.path().join("config.json"),
        r#"{"dim": 8, "max_seq_len": 16, "model_name": "kora-synthetic-smoke"}"#,
    )
    .expect("write config.json");

    let config = OnnxModelConfig::from_dir(dir.path()).expect("parse synthetic OnnxModelConfig");
    let embedder = OnnxEmbedder::load(&config)
        .expect("load real onnxruntime.dll and synthetic ONNX model via ort");

    assert!(embedder.is_neural(), "expected neural OnnxEmbedder");
    assert_eq!(embedder.dim(), DIM);

    let expected_hello = expected_normalized_vec(&[1, 4, 2]);
    let expected_pair = expected_normalized_vec(&[1, 5, 6, 2]);

    let batch = embedder.embed_batch(&["hello", "kora world"]);
    assert_eq!(batch.len(), 2);
    for row in &batch {
        assert_eq!(row.len(), DIM);
        assert!(row.iter().all(|v| v.is_finite()), "non-finite embedding: {row:?}");
    }
    let hello_diff = max_abs_diff(&batch[0], &expected_hello);
    let pair_diff = max_abs_diff(&batch[1], &expected_pair);
    assert!(
        hello_diff < 1e-5,
        "batch[0] mismatch: max_abs_diff={hello_diff}, actual={:?}, expected={expected_hello:?}",
        batch[0]
    );
    assert!(
        pair_diff < 1e-5,
        "batch[1] mismatch: max_abs_diff={pair_diff}, actual={:?}, expected={expected_pair:?}",
        batch[1]
    );
    assert!(
        (batch[0][0] - batch[1][0]).abs() > 1e-3,
        "inputs did not influence ONNX output: {:?} vs {:?}",
        batch[0],
        batch[1]
    );

    let single = embedder.embed("hello");
    let single_diff = max_abs_diff(&single, &expected_hello);
    assert!(
        single_diff < 1e-5,
        "single embed mismatch: max_abs_diff={single_diff}, actual={single:?}, expected={expected_hello:?}"
    );
}
