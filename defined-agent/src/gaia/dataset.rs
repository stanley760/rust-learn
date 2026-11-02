use anyhow::Context;
use arrow_array::cast::AsArray;
use arrow_array::{Array, StructArray};
use backon::{ExponentialBuilder, Retryable};
use bytes::Bytes;
use parquet::arrow::arrow_reader::ParquetRecordBatchReader;
use std::time::Duration;

use crate::gaia::model::{AnnotatorMetadata, GaiaRow};

/// GAIA 数据集的下载来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatasetSource {
    /// 魔搭 ModelScope（默认）。
    ///
    /// `gaia-benchmark/GAIA` 已完整镜像了 HF 上的全部文件（含 level1/2/3
    /// 元数据与 2023/validation 附件），且**不需要 token**，国内直连稳定。
    ModelScope,

    /// HuggingFace 官方仓库。
    ///
    /// 该仓库是 gated 数据集，必须携带已授权的 `HF_TOKEN`；国内网络下
    /// 官方域名常不可达，只能配 `HF_ENDPOINT=https://hf-mirror.com` 走镜像。
    HuggingFace,
}

impl DatasetSource {
    /// 从环境变量 `GAIA_DATASET_SOURCE` 解析数据源。
    ///
    /// 取值 `modelscope`（默认）/ `hf`；未设置或无法识别时都回退到魔搭。
    pub fn from_env() -> Self {
        match std::env::var("GAIA_DATASET_SOURCE")
            .unwrap_or_default()
            .trim()
            .to_lowercase()
            .as_str()
        {
            "hf" | "huggingface" => Self::HuggingFace,
            _ => Self::ModelScope,
        }
    }

    /// 该来源的展示名，用于日志。
    pub fn label(&self) -> &'static str {
        match self {
            Self::ModelScope => "魔搭 ModelScope",
            Self::HuggingFace => "HuggingFace",
        }
    }
}

/// GAIA 元数据 parquet 在仓库中的相对路径。
const METADATA_PATH: &str = "2023/validation/metadata.level1.parquet";

/// 魔搭端点。国内直连，无需改动。
fn modelscope_endpoint() -> String {
    std::env::var("MODELSCOPE_ENDPOINT")
        .unwrap_or_else(|_| "https://modelscope.cn".to_string())
        .trim_end_matches('/')
        .to_string()
}

/// 魔搭上的 GAIA 数据集仓库（namespace/name）。
fn modelscope_repo() -> String {
    std::env::var("GAIA_MODELSCOPE_REPO")
        .unwrap_or_else(|_| "gaia-benchmark/GAIA".to_string())
        .trim_matches('/')
        .to_string()
}

/// HuggingFace 端点。
///
/// 默认走国内可直连的 hf-mirror；官方域名在部分网络环境下不可达，
/// 可用环境变量 `HF_ENDPOINT` 覆盖（如 `https://huggingface.co`）。
fn hf_endpoint() -> String {
    std::env::var("HF_ENDPOINT")
        .unwrap_or_else(|_| "https://hf-mirror.com".to_string())
        .trim_end_matches('/')
        .to_string()
}

/// 拼出数据集内某个文件的下载地址。
///
/// `path` 是仓库内相对路径，例如 `2023/validation/metadata.level1.parquet`。
pub fn file_url(source: DatasetSource, path: &str) -> String {
    match source {
        DatasetSource::ModelScope => format!(
            "{}/datasets/{}/resolve/master/{path}",
            modelscope_endpoint(),
            modelscope_repo()
        ),
        DatasetSource::HuggingFace => format!(
            "{}/datasets/gaia-benchmark/GAIA/resolve/main/{path}",
            hf_endpoint()
        ),
    }
}

/// 读取 GAIA Level 1 验证集。
///
/// 默认从魔搭 ModelScope 下载（免鉴权、国内直连）；把环境变量
/// `GAIA_DATASET_SOURCE` 设为 `hf` 则改用 HuggingFace。
///
/// 两种来源都直接下载仓库中的 parquet 并解析，不依赖 HuggingFace 的
/// datasets-server 服务（该服务在国内网络下通常不可达）。
pub async fn load_gaia_level1() -> anyhow::Result<Vec<GaiaRow>> {
    let source = DatasetSource::from_env();
    let url = file_url(source, METADATA_PATH);

    // 魔搭公开数据集无需 token；HF 的 gated 数据集必须带 token。
    let token = match source {
        DatasetSource::ModelScope => std::env::var("MODELSCOPE_ACCESS_TOKEN").ok(),
        DatasetSource::HuggingFace => Some(
            std::env::var("HF_TOKEN").context("HF_TOKEN not found（使用 hf 数据源时必填）")?,
        ),
    };

    tracing::info!("从{} 下载 GAIA Level 1 元数据：{url}", source.label());

    let bytes = download(url, token).await?;
    parse_gaia_parquet(&bytes)
}

/// 魔搭 CDN 会拒绝空 User-Agent 的请求（返回 403），必须显式带上。
const USER_AGENT: &str = "defined-agent/0.1 (GAIA dataset loader)";

/// 下载文件内容，失败时指数退避重试。
async fn download(url: String, token: Option<String>) -> anyhow::Result<Bytes> {
    let op = || async {
        let mut request = reqwest::Client::new()
            .get(&url)
            .header(reqwest::header::USER_AGENT, USER_AGENT);
        if let Some(token) = token.as_deref() {
            request = request.bearer_auth(token);
        }

        request
            .send()
            .await
            .with_context(|| format!("failed to request {url}"))?
            .error_for_status()
            .with_context(|| format!("failed to download GAIA metadata from {url}"))?
            .bytes()
            .await
            .context("failed to read GAIA metadata body")
    };

    op.retry(
        ExponentialBuilder::default()
            .with_min_delay(Duration::from_millis(500))
            .with_max_times(3)
            .with_jitter(),
    )
    .notify(|err: &anyhow::Error, dur: Duration| {
        tracing::warn!("下载 GAIA 数据集失败({err:#})，{dur:?} 后重试");
    })
    .await
}

/// 解析 GAIA 元数据 parquet。
///
/// 列类型（实测）：`task_id` / `Question` / `Level` / `Final answer` /
/// `file_name` / `file_path` 均为 `Utf8`；`Annotator Metadata` 是嵌套
/// `Struct`，而非 JSON 字符串。
fn parse_gaia_parquet(bytes: &[u8]) -> anyhow::Result<Vec<GaiaRow>> {
    // parquet 的 ChunkReader 需要拥有所有权的字节容器。
    let reader = ParquetRecordBatchReader::try_new(Bytes::copy_from_slice(bytes), 1024)?;
    let mut rows = Vec::new();

    for batch in reader {
        let batch = batch.context("failed to read parquet batch")?;

        let task_id = string_column(&batch, "task_id")?;
        let question = string_column(&batch, "Question")?;
        let level = string_column(&batch, "Level")?;
        let final_answer = string_column(&batch, "Final answer")?;
        let file_name = string_column(&batch, "file_name")?;
        let file_path = string_column(&batch, "file_path")?;
        let metadata = metadata_column(&batch, "Annotator Metadata")?;

        for i in 0..batch.num_rows() {
            rows.push(GaiaRow {
                task_id: task_id.value(i).to_string(),
                question: question.value(i).to_string(),
                level: level.value(i).to_string(),
                final_answer: final_answer.value(i).to_string(),
                file_name: file_name.value(i).to_string(),
                file_path: (!file_path.is_null(i)).then(|| file_path.value(i).to_string()),
                annotator_metadata: metadata_at(&metadata, i),
            });
        }
    }

    Ok(rows)
}

/// 取出一个 `Utf8` 列。
fn string_column<'a>(
    batch: &'a arrow_array::RecordBatch,
    name: &str,
) -> anyhow::Result<&'a arrow_array::StringArray> {
    let column = batch
        .column_by_name(name)
        .with_context(|| format!("missing column: {name}"))?;

    Ok(column.as_string::<i32>())
}

/// 取出 `Annotator Metadata` 结构体列。
fn metadata_column<'a>(
    batch: &'a arrow_array::RecordBatch,
    name: &str,
) -> anyhow::Result<&'a StructArray> {
    let column = batch
        .column_by_name(name)
        .with_context(|| format!("missing column: {name}"))?;

    column
        .as_any()
        .downcast_ref::<StructArray>()
        .with_context(|| format!("column {name} is not a struct column"))
}

/// 读取第 `row` 行的 `Annotator Metadata`。
///
/// 子字段缺失或为 null 时退化为空串，避免个别脏数据导致整批失败。
fn metadata_at(metadata: &StructArray, row: usize) -> AnnotatorMetadata {
    let field = |name: &str| -> String {
        metadata
            .column_by_name(name)
            .map(|column| column.as_string::<i32>())
            .and_then(|column| {
                if column.is_null(row) {
                    None
                } else {
                    Some(column.value(row).to_string())
                }
            })
            .unwrap_or_default()
    };

    AnnotatorMetadata {
        steps: field("Steps"),
        number_of_steps: field("Number of steps"),
        how_long_did_this_take: field("How long did this take?"),
        tools: field("Tools"),
        number_of_tools: field("Number of tools"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 未设置环境变量时默认走魔搭。
    #[test]
    fn defaults_to_modelscope() {
        assert_eq!(DatasetSource::from_env(), DatasetSource::ModelScope);
    }

    /// 魔搭的下载地址应指向 resolve 接口。
    #[test]
    fn builds_modelscope_url() {
        let url = file_url(DatasetSource::ModelScope, METADATA_PATH);
        assert_eq!(
            url,
            "https://modelscope.cn/datasets/gaia-benchmark/GAIA/resolve/master/2023/validation/metadata.level1.parquet"
        );
    }

    /// HF 的下载地址应指向官方仓库的 resolve 接口。
    #[test]
    fn builds_huggingface_url() {
        let url = file_url(DatasetSource::HuggingFace, METADATA_PATH);
        assert_eq!(
            url,
            "https://hf-mirror.com/datasets/gaia-benchmark/GAIA/resolve/main/2023/validation/metadata.level1.parquet"
        );
    }

    /// 附件同样走 resolve 接口，路径原样拼接。
    #[test]
    fn builds_attachment_url() {
        let url = file_url(
            DatasetSource::ModelScope,
            "2023/validation/076c8171-9b3b-49b9-a477-244d2a532826.xlsx",
        );
        assert!(url.ends_with("/resolve/master/2023/validation/076c8171-9b3b-49b9-a477-244d2a532826.xlsx"));
    }
}
