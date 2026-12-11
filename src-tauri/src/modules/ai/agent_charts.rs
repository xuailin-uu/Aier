use crate::error::{AppErrorDto, AppResult};
use serde::{Deserialize, Serialize};
use specta::Type;

const MAX_SURFACE_BYTES: usize = 16 * 1024;
const CATALOG: &str = "urn:tools-desktop:a2ui:charts:v1";

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChartSurface {
    version: String,
    create_surface: ChartCreation,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChartCreation {
    surface_id: String,
    catalog_id: String,
    components: [ChartComponent; 1],
    data_model: ChartDataModel,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields)]
struct ChartComponent {
    id: String,
    component: String,
    data: ChartBinding,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields)]
struct ChartBinding {
    #[serde(rename = "@path")]
    path: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields)]
struct ChartDataModel {
    chart: ChartData,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields)]
struct ChartData {
    kind: ChartKind,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    unit: Option<String>,
    categories: Vec<String>,
    series: Vec<ChartSeries>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
enum ChartKind {
    Line,
    Bar,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, Type)]
#[serde(deny_unknown_fields)]
struct ChartSeries {
    label: String,
    values: Vec<Option<f64>>,
}

impl ChartSurface {
    pub(crate) fn admit(value: serde_json::Value, id: String) -> AppResult<Self> {
        if serde_json::to_vec(&value).map_or(true, |bytes| bytes.len() > MAX_SURFACE_BYTES) {
            return Err(invalid());
        }
        let mut surface: Self = serde_json::from_value(value).map_err(|_| invalid())?;
        let creation = &mut surface.create_surface;
        let [root] = &creation.components;
        let data = &creation.data_model.chart;
        if surface.version != "1.0"
            || creation.surface_id != "chart"
            || creation.catalog_id != CATALOG
            || root.id != "root"
            || root.component != "Chart"
            || root.data.path != "/chart"
            || !data.valid()
        {
            return Err(invalid());
        }
        creation.surface_id = id;
        Ok(surface)
    }

    pub(crate) fn id(&self) -> &str {
        &self.create_surface.surface_id
    }
}

impl ChartData {
    fn valid(&self) -> bool {
        valid_label(&self.title)
            && self.unit.as_deref().is_none_or(valid_label)
            && (1..=120).contains(&self.categories.len())
            && self.categories.iter().all(|item| valid_label(item))
            && (1..=4).contains(&self.series.len())
            && self.series.iter().all(|series| {
                valid_label(&series.label)
                    && series.values.len() == self.categories.len()
                    && series.values.iter().any(Option::is_some)
                    && series
                        .values
                        .iter()
                        .flatten()
                        .all(|value| value.is_finite())
            })
    }
}

fn valid_label(value: &str) -> bool {
    !value.trim().is_empty()
        && value.encode_utf16().count() <= 160
        && !value.chars().any(char::is_control)
}

fn invalid() -> AppErrorDto {
    AppErrorDto::new(
        "ai.agent_chart_invalid",
        "图表数据无效或超过大小限制，请核对类别与数值系列",
    )
}
