#[derive(serde::Deserialize, serde::Serialize)]
pub struct ComparisonOptions {
    pub url_prefix: String,
    pub threshold_pixel: Option<u64>,
    pub threshold_rate: f64,
    pub matching_threshold: f64,
    pub enable_antialias: bool,
}
