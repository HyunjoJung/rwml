//! Chart part XML generation: chart space, axes, series and data labels.

use super::*;

pub(super) fn chart_xml(chart: &Chart, chart_id: u32, workbook_rid: Option<&str>) -> String {
    let cat_axis_id = 10_000u32.saturating_add(chart_id.saturating_mul(2));
    let val_axis_id = cat_axis_id.saturating_add(1);
    let ser_axis_id = val_axis_id.saturating_add(1);
    let mut out = String::new();
    out.push_str(XML_DECL);
    out.push_str(&format!(
        r#"<c:chartSpace xmlns:c="{C_NS}" xmlns:a="{A_NS}" xmlns:r="{R_NS}">"#
    ));
    out.push_str(
        r#"<c:date1904 val="0"/><c:lang val="en-US"/><c:roundedCorners val="0"/><c:chart>"#,
    );
    if let Some(title) = non_empty_trimmed(chart.title.as_deref()) {
        write_chart_title(&mut out, title);
    }
    out.push_str("<c:plotArea><c:layout/>");
    match chart.kind {
        ChartKind::Bar => write_bar_or_column_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            "bar",
            "clustered",
        ),
        ChartKind::StackedBar => {
            write_bar_or_column_chart(&mut out, chart, cat_axis_id, val_axis_id, "bar", "stacked")
        }
        ChartKind::PercentStackedBar => write_bar_or_column_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            "bar",
            "percentStacked",
        ),
        ChartKind::Bar3D => write_bar_or_column_3d_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            "bar",
            "clustered",
        ),
        ChartKind::StackedBar3D => write_bar_or_column_3d_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            "bar",
            "stacked",
        ),
        ChartKind::PercentStackedBar3D => write_bar_or_column_3d_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            "bar",
            "percentStacked",
        ),
        ChartKind::Column => write_bar_or_column_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            "col",
            "clustered",
        ),
        ChartKind::StackedColumn => {
            write_bar_or_column_chart(&mut out, chart, cat_axis_id, val_axis_id, "col", "stacked")
        }
        ChartKind::PercentStackedColumn => write_bar_or_column_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            "col",
            "percentStacked",
        ),
        ChartKind::Column3D => write_bar_or_column_3d_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            "col",
            "clustered",
        ),
        ChartKind::StackedColumn3D => write_bar_or_column_3d_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            "col",
            "stacked",
        ),
        ChartKind::PercentStackedColumn3D => write_bar_or_column_3d_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            "col",
            "percentStacked",
        ),
        ChartKind::Line => write_line_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            "circle",
            "standard",
            false,
        ),
        ChartKind::LineNoMarkers => write_line_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            "none",
            "standard",
            false,
        ),
        ChartKind::SmoothLine => write_line_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            "circle",
            "standard",
            true,
        ),
        ChartKind::StackedLine => write_line_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            "circle",
            "stacked",
            false,
        ),
        ChartKind::PercentStackedLine => write_line_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            "circle",
            "percentStacked",
            false,
        ),
        ChartKind::Line3D => {
            write_line_3d_chart(&mut out, chart, cat_axis_id, val_axis_id, ser_axis_id)
        }
        ChartKind::Area => write_area_chart(&mut out, chart, cat_axis_id, val_axis_id, "standard"),
        ChartKind::StackedArea => {
            write_area_chart(&mut out, chart, cat_axis_id, val_axis_id, "stacked")
        }
        ChartKind::PercentStackedArea => {
            write_area_chart(&mut out, chart, cat_axis_id, val_axis_id, "percentStacked")
        }
        ChartKind::Area3D => write_area_3d_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            ser_axis_id,
            "standard",
        ),
        ChartKind::StackedArea3D => write_area_3d_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            ser_axis_id,
            "stacked",
        ),
        ChartKind::PercentStackedArea3D => write_area_3d_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            ser_axis_id,
            "percentStacked",
        ),
        ChartKind::Radar => {
            write_radar_chart(&mut out, chart, cat_axis_id, val_axis_id, "standard")
        }
        ChartKind::RadarWithMarkers => {
            write_radar_chart(&mut out, chart, cat_axis_id, val_axis_id, "marker")
        }
        ChartKind::FilledRadar => {
            write_radar_chart(&mut out, chart, cat_axis_id, val_axis_id, "filled")
        }
        ChartKind::Scatter => write_scatter_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            "lineMarker",
            "circle",
        ),
        ChartKind::ScatterMarkers => write_scatter_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            "marker",
            "circle",
        ),
        ChartKind::ScatterLines => {
            write_scatter_chart(&mut out, chart, cat_axis_id, val_axis_id, "line", "none")
        }
        ChartKind::ScatterSmooth => write_scatter_chart(
            &mut out,
            chart,
            cat_axis_id,
            val_axis_id,
            "smoothMarker",
            "circle",
        ),
        ChartKind::ScatterSmoothNoMarkers => {
            write_scatter_chart(&mut out, chart, cat_axis_id, val_axis_id, "smooth", "none")
        }
        ChartKind::Bubble | ChartKind::Bubble3D => {
            write_bubble_chart(&mut out, chart, cat_axis_id, val_axis_id)
        }
        ChartKind::Pie => write_pie_chart(&mut out, chart, false),
        ChartKind::ExplodedPie => write_pie_chart(&mut out, chart, true),
        ChartKind::Pie3D => write_pie_3d_chart(&mut out, chart, false),
        ChartKind::ExplodedPie3D => write_pie_3d_chart(&mut out, chart, true),
        ChartKind::PieOfPie => write_of_pie_chart(&mut out, chart, "pie"),
        ChartKind::BarOfPie => write_of_pie_chart(&mut out, chart, "bar"),
        ChartKind::Doughnut => write_doughnut_chart(&mut out, chart, false),
        ChartKind::ExplodedDoughnut => write_doughnut_chart(&mut out, chart, true),
        ChartKind::Surface => {
            write_surface_chart(&mut out, chart, cat_axis_id, val_axis_id, ser_axis_id)
        }
        ChartKind::Surface3D => {
            write_surface_3d_chart(&mut out, chart, cat_axis_id, val_axis_id, ser_axis_id)
        }
        ChartKind::StockHighLowClose => {
            write_stock_chart(&mut out, chart, cat_axis_id, val_axis_id, false)
        }
        ChartKind::Stock => write_stock_chart(&mut out, chart, cat_axis_id, val_axis_id, true),
        ChartKind::Waterfall
        | ChartKind::Treemap
        | ChartKind::Sunburst
        | ChartKind::Histogram
        | ChartKind::BoxWhisker
        | ChartKind::Funnel => {}
    }
    match chart.kind {
        ChartKind::Pie
        | ChartKind::ExplodedPie
        | ChartKind::Pie3D
        | ChartKind::ExplodedPie3D
        | ChartKind::PieOfPie
        | ChartKind::BarOfPie
        | ChartKind::Doughnut
        | ChartKind::ExplodedDoughnut
        | ChartKind::Waterfall
        | ChartKind::Treemap
        | ChartKind::Sunburst
        | ChartKind::Histogram
        | ChartKind::BoxWhisker
        | ChartKind::Funnel => {}
        ChartKind::Scatter
        | ChartKind::ScatterMarkers
        | ChartKind::ScatterLines
        | ChartKind::ScatterSmooth
        | ChartKind::ScatterSmoothNoMarkers
        | ChartKind::Bubble
        | ChartKind::Bubble3D => write_scatter_axes(&mut out, cat_axis_id, val_axis_id),
        ChartKind::Line3D
        | ChartKind::Area3D
        | ChartKind::StackedArea3D
        | ChartKind::PercentStackedArea3D
        | ChartKind::Surface
        | ChartKind::Surface3D => {
            write_surface_axes(&mut out, cat_axis_id, val_axis_id, ser_axis_id)
        }
        _ => write_chart_axes(&mut out, chart.kind, cat_axis_id, val_axis_id),
    }
    out.push_str("</c:plotArea>");
    if chart.series.len() > 1 {
        out.push_str(
            r#"<c:legend><c:legendPos val="r"/><c:layout/><c:overlay val="0"/></c:legend>"#,
        );
    }
    out.push_str(r#"<c:plotVisOnly val="1"/><c:dispBlanksAs val="gap"/></c:chart>"#);
    if let Some(rid) = workbook_rid {
        out.push_str(&format!(
            r#"<c:externalData r:id="{}"><c:autoUpdate val="0"/></c:externalData>"#,
            esc_attr(rid)
        ));
    }
    out.push_str(r#"<c:printSettings><c:headerFooter/><c:pageMargins b="0.75" l="0.7" r="0.7" t="0.75" header="0.3" footer="0.3"/><c:pageSetup/></c:printSettings>"#);
    out.push_str("</c:chartSpace>");
    out
}

pub(super) fn chart_ex_xml(chart: &Chart, chart_id: u32, layout_id: &str) -> String {
    let mut out = String::new();
    out.push_str(XML_DECL);
    out.push_str(&format!(
        r#"<cx:chartSpace xmlns:cx="{CX_NS}" xmlns:a="{A_NS}" xmlns:r="{R_NS}">"#
    ));
    out.push_str("<cx:chartData>");
    for (index, series) in chart.series.iter().enumerate() {
        write_chart_ex_data(&mut out, chart, series, chart_id, index);
    }
    out.push_str("</cx:chartData><cx:chart>");
    if let Some(title) = non_empty_trimmed(chart.title.as_deref()) {
        write_chart_ex_title(&mut out, title);
    }
    out.push_str("<cx:plotArea><cx:plotAreaRegion>");
    for (index, series) in chart.series.iter().enumerate() {
        let data_id = chart_ex_data_id(chart_id, index);
        out.push_str(&format!(r#"<cx:series layoutId="{layout_id}">"#));
        write_chart_ex_series_title(&mut out, &series.name);
        out.push_str(&format!(r#"<cx:dataId val="{data_id}"/></cx:series>"#));
    }
    out.push_str(
        r#"</cx:plotAreaRegion><cx:axis id="0"><cx:catScaling/><cx:tickLabels/></cx:axis><cx:axis id="1"><cx:valScaling/><cx:majorGridlines/><cx:tickLabels/></cx:axis></cx:plotArea>"#,
    );
    if chart.series.len() > 1 {
        out.push_str(r#"<cx:legend pos="r" align="ctr" overlay="0"/>"#);
    }
    out.push_str("</cx:chart></cx:chartSpace>");
    out
}

pub(super) fn chart_ex_data_id(chart_id: u32, series_index: usize) -> String {
    format!("rwml-chart-ex-{chart_id}-{series_index}")
}

pub(super) fn write_chart_ex_data(
    out: &mut String,
    chart: &Chart,
    series: &ChartSeries,
    chart_id: u32,
    series_index: usize,
) {
    let data_id = chart_ex_data_id(chart_id, series_index);
    out.push_str(&format!(r#"<cx:data id="{data_id}">"#));
    out.push_str(r#"<cx:strDim type="cat"><cx:lvl>"#);
    for (index, category) in chart.categories.iter().enumerate() {
        out.push_str(&format!(
            r#"<cx:pt idx="{index}"><cx:v>{}</cx:v></cx:pt>"#,
            esc_text(category)
        ));
    }
    out.push_str(r#"</cx:lvl></cx:strDim><cx:numDim type="val"><cx:lvl>"#);
    for (index, value) in series.values.iter().enumerate() {
        out.push_str(&format!(
            r#"<cx:pt idx="{index}"><cx:v>{}</cx:v></cx:pt>"#,
            format_chart_number(*value)
        ));
    }
    out.push_str("</cx:lvl></cx:numDim></cx:data>");
}

pub(super) fn write_chart_ex_title(out: &mut String, title: &str) {
    out.push_str(r#"<cx:title pos="t" align="ctr" overlay="0"><cx:tx><cx:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>"#);
    out.push_str(&esc_text(title));
    out.push_str("</a:t></a:r></a:p></cx:rich></cx:tx></cx:title>");
}

pub(super) fn write_chart_ex_series_title(out: &mut String, title: &str) {
    let title = title.trim();
    if title.is_empty() {
        return;
    }
    out.push_str(r#"<cx:tx><cx:txData><cx:strDim type="tx"><cx:lvl><cx:pt idx="0"><cx:v>"#);
    out.push_str(&esc_text(title));
    out.push_str("</cx:v></cx:pt></cx:lvl></cx:strDim></cx:txData></cx:tx>");
}

pub(super) fn write_chart_title(out: &mut String, title: &str) {
    out.push_str("<c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>");
    out.push_str(&esc_text(title));
    out.push_str("</a:t></a:r></a:p></c:rich></c:tx><c:layout/><c:overlay val=\"0\"/></c:title>");
}

pub(super) fn write_bar_or_column_chart(
    out: &mut String,
    chart: &Chart,
    cat_axis_id: u32,
    val_axis_id: u32,
    bar_dir: &str,
    grouping: &str,
) {
    out.push_str(&format!(
        r#"<c:barChart><c:barDir val="{bar_dir}"/><c:grouping val="{grouping}"/><c:varyColors val="0"/>"#
    ));
    for (index, series) in chart.series.iter().enumerate() {
        out.push_str(&format!(
            r#"<c:ser><c:idx val="{index}"/><c:order val="{index}"/><c:tx><c:v>{}</c:v></c:tx>"#,
            esc_text(&series.name)
        ));
        write_chart_categories(out, &chart.categories);
        write_chart_values(out, &series.values);
        out.push_str("</c:ser>");
    }
    if matches!(grouping, "stacked" | "percentStacked") {
        out.push_str(r#"<c:overlap val="100"/>"#);
    }
    out.push_str(&format!(
        r#"<c:axId val="{cat_axis_id}"/><c:axId val="{val_axis_id}"/></c:barChart>"#
    ));
}

pub(super) fn write_bar_or_column_3d_chart(
    out: &mut String,
    chart: &Chart,
    cat_axis_id: u32,
    val_axis_id: u32,
    bar_dir: &str,
    grouping: &str,
) {
    out.push_str(&format!(
        r#"<c:bar3DChart><c:barDir val="{bar_dir}"/><c:grouping val="{grouping}"/><c:varyColors val="0"/>"#
    ));
    for (index, series) in chart.series.iter().enumerate() {
        out.push_str(&format!(
            r#"<c:ser><c:idx val="{index}"/><c:order val="{index}"/><c:tx><c:v>{}</c:v></c:tx>"#,
            esc_text(&series.name)
        ));
        write_chart_categories(out, &chart.categories);
        write_chart_values(out, &series.values);
        out.push_str("</c:ser>");
    }
    let shape = chart_shape_value(chart.shape);
    if matches!(grouping, "stacked" | "percentStacked") {
        out.push_str(r#"<c:overlap val="100"/>"#);
    }
    out.push_str(&format!(
        r#"<c:gapWidth val="150"/><c:gapDepth val="150"/><c:shape val="{shape}"/><c:axId val="{cat_axis_id}"/><c:axId val="{val_axis_id}"/></c:bar3DChart>"#
    ));
}

pub(super) fn chart_shape_value(shape: ChartShape) -> &'static str {
    match shape {
        ChartShape::Box => "box",
        ChartShape::Cylinder => "cylinder",
        ChartShape::Cone => "cone",
        ChartShape::ConeToMax => "coneToMax",
        ChartShape::Pyramid => "pyramid",
        ChartShape::PyramidToMax => "pyramidToMax",
    }
}

pub(super) fn write_line_chart(
    out: &mut String,
    chart: &Chart,
    cat_axis_id: u32,
    val_axis_id: u32,
    marker_symbol: &str,
    grouping: &str,
    smooth: bool,
) {
    out.push_str(&format!(
        r#"<c:lineChart><c:grouping val="{grouping}"/><c:varyColors val="0"/>"#
    ));
    for (index, series) in chart.series.iter().enumerate() {
        out.push_str(&format!(
            r#"<c:ser><c:idx val="{index}"/><c:order val="{index}"/><c:tx><c:v>{}</c:v></c:tx><c:marker><c:symbol val="{marker_symbol}"/></c:marker>"#,
            esc_text(&series.name)
        ));
        write_chart_categories(out, &chart.categories);
        write_chart_values(out, &series.values);
        out.push_str("</c:ser>");
    }
    if smooth {
        out.push_str(r#"<c:smooth val="1"/>"#);
    }
    out.push_str(&format!(
        r#"<c:axId val="{cat_axis_id}"/><c:axId val="{val_axis_id}"/></c:lineChart>"#
    ));
}

pub(super) fn write_line_3d_chart(
    out: &mut String,
    chart: &Chart,
    cat_axis_id: u32,
    val_axis_id: u32,
    ser_axis_id: u32,
) {
    out.push_str(r#"<c:line3DChart><c:grouping val="standard"/><c:varyColors val="0"/>"#);
    for (index, series) in chart.series.iter().enumerate() {
        out.push_str(&format!(
            r#"<c:ser><c:idx val="{index}"/><c:order val="{index}"/><c:tx><c:v>{}</c:v></c:tx><c:marker><c:symbol val="circle"/></c:marker>"#,
            esc_text(&series.name)
        ));
        write_chart_categories(out, &chart.categories);
        write_chart_values(out, &series.values);
        out.push_str("</c:ser>");
    }
    out.push_str(&format!(
        r#"<c:gapDepth val="150"/><c:axId val="{cat_axis_id}"/><c:axId val="{val_axis_id}"/><c:axId val="{ser_axis_id}"/></c:line3DChart>"#
    ));
}

pub(super) fn write_area_chart(
    out: &mut String,
    chart: &Chart,
    cat_axis_id: u32,
    val_axis_id: u32,
    grouping: &str,
) {
    out.push_str(&format!(
        r#"<c:areaChart><c:grouping val="{grouping}"/><c:varyColors val="0"/>"#
    ));
    for (index, series) in chart.series.iter().enumerate() {
        out.push_str(&format!(
            r#"<c:ser><c:idx val="{index}"/><c:order val="{index}"/><c:tx><c:v>{}</c:v></c:tx>"#,
            esc_text(&series.name)
        ));
        write_chart_categories(out, &chart.categories);
        write_chart_values(out, &series.values);
        out.push_str("</c:ser>");
    }
    out.push_str(&format!(
        r#"<c:axId val="{cat_axis_id}"/><c:axId val="{val_axis_id}"/></c:areaChart>"#
    ));
}

pub(super) fn write_area_3d_chart(
    out: &mut String,
    chart: &Chart,
    cat_axis_id: u32,
    val_axis_id: u32,
    ser_axis_id: u32,
    grouping: &str,
) {
    out.push_str(&format!(
        r#"<c:area3DChart><c:grouping val="{grouping}"/><c:varyColors val="0"/>"#
    ));
    for (index, series) in chart.series.iter().enumerate() {
        out.push_str(&format!(
            r#"<c:ser><c:idx val="{index}"/><c:order val="{index}"/><c:tx><c:v>{}</c:v></c:tx>"#,
            esc_text(&series.name)
        ));
        write_chart_categories(out, &chart.categories);
        write_chart_values(out, &series.values);
        out.push_str("</c:ser>");
    }
    out.push_str(&format!(
        r#"<c:gapDepth val="150"/><c:axId val="{cat_axis_id}"/><c:axId val="{val_axis_id}"/><c:axId val="{ser_axis_id}"/></c:area3DChart>"#
    ));
}

pub(super) fn write_radar_chart(
    out: &mut String,
    chart: &Chart,
    cat_axis_id: u32,
    val_axis_id: u32,
    style: &str,
) {
    out.push_str(&format!(
        r#"<c:radarChart><c:radarStyle val="{style}"/><c:varyColors val="0"/>"#
    ));
    for (index, series) in chart.series.iter().enumerate() {
        out.push_str(&format!(
            r#"<c:ser><c:idx val="{index}"/><c:order val="{index}"/><c:tx><c:v>{}</c:v></c:tx><c:marker><c:symbol val="circle"/></c:marker>"#,
            esc_text(&series.name)
        ));
        write_chart_categories(out, &chart.categories);
        write_chart_values(out, &series.values);
        out.push_str("</c:ser>");
    }
    out.push_str(&format!(
        r#"<c:axId val="{cat_axis_id}"/><c:axId val="{val_axis_id}"/></c:radarChart>"#
    ));
}

pub(super) fn write_scatter_chart(
    out: &mut String,
    chart: &Chart,
    x_axis_id: u32,
    y_axis_id: u32,
    style: &str,
    marker_symbol: &str,
) {
    out.push_str(&format!(
        r#"<c:scatterChart><c:scatterStyle val="{style}"/><c:varyColors val="0"/>"#
    ));
    for (index, series) in chart.series.iter().enumerate() {
        out.push_str(&format!(
            r#"<c:ser><c:idx val="{index}"/><c:order val="{index}"/><c:tx><c:v>{}</c:v></c:tx><c:marker><c:symbol val="{marker_symbol}"/></c:marker>"#,
            esc_text(&series.name)
        ));
        write_chart_x_values(out, series.values.len());
        write_chart_y_values(out, &series.values);
        out.push_str("</c:ser>");
    }
    out.push_str(&format!(
        r#"<c:axId val="{x_axis_id}"/><c:axId val="{y_axis_id}"/></c:scatterChart>"#
    ));
}

pub(super) fn write_bubble_chart(out: &mut String, chart: &Chart, x_axis_id: u32, y_axis_id: u32) {
    out.push_str(r#"<c:bubbleChart><c:varyColors val="0"/>"#);
    for (index, series) in chart.series.iter().enumerate() {
        out.push_str(&format!(
            r#"<c:ser><c:idx val="{index}"/><c:order val="{index}"/><c:tx><c:v>{}</c:v></c:tx>"#,
            esc_text(&series.name)
        ));
        write_chart_x_values(out, series.values.len());
        write_chart_y_values(out, &series.values);
        write_chart_bubble_sizes(out, series, series.values.len());
        out.push_str("</c:ser>");
    }
    if chart.kind == ChartKind::Bubble3D {
        out.push_str(r#"<c:bubble3D val="1"/>"#);
    }
    out.push_str(&format!(
        r#"<c:bubbleScale val="100"/><c:showNegBubbles val="0"/><c:axId val="{x_axis_id}"/><c:axId val="{y_axis_id}"/></c:bubbleChart>"#
    ));
}

pub(super) fn write_pie_chart(out: &mut String, chart: &Chart, exploded: bool) {
    out.push_str(r#"<c:pieChart><c:varyColors val="1"/>"#);
    for (index, series) in chart.series.iter().take(1).enumerate() {
        out.push_str(&format!(
            r#"<c:ser><c:idx val="{index}"/><c:order val="{index}"/><c:tx><c:v>{}</c:v></c:tx>"#,
            esc_text(&series.name)
        ));
        if exploded {
            out.push_str(r#"<c:explosion val="25"/>"#);
        }
        write_chart_categories(out, &chart.categories);
        write_chart_values(out, &series.values);
        out.push_str("</c:ser>");
    }
    out.push_str(r#"<c:firstSliceAng val="0"/></c:pieChart>"#);
}

pub(super) fn write_pie_3d_chart(out: &mut String, chart: &Chart, exploded: bool) {
    out.push_str(r#"<c:pie3DChart><c:varyColors val="1"/>"#);
    for (index, series) in chart.series.iter().take(1).enumerate() {
        out.push_str(&format!(
            r#"<c:ser><c:idx val="{index}"/><c:order val="{index}"/><c:tx><c:v>{}</c:v></c:tx>"#,
            esc_text(&series.name)
        ));
        if exploded {
            out.push_str(r#"<c:explosion val="25"/>"#);
        }
        write_chart_categories(out, &chart.categories);
        write_chart_values(out, &series.values);
        out.push_str("</c:ser>");
    }
    out.push_str(r#"<c:firstSliceAng val="0"/></c:pie3DChart>"#);
}

pub(super) fn write_of_pie_chart(out: &mut String, chart: &Chart, of_pie_type: &str) {
    out.push_str(&format!(
        r#"<c:ofPieChart><c:ofPieType val="{of_pie_type}"/><c:varyColors val="1"/>"#
    ));
    for (index, series) in chart.series.iter().take(1).enumerate() {
        out.push_str(&format!(
            r#"<c:ser><c:idx val="{index}"/><c:order val="{index}"/><c:tx><c:v>{}</c:v></c:tx>"#,
            esc_text(&series.name)
        ));
        write_chart_categories(out, &chart.categories);
        write_chart_values(out, &series.values);
        out.push_str("</c:ser>");
    }
    out.push_str(
        r#"<c:gapWidth val="150"/><c:splitType val="auto"/><c:secondPieSize val="75"/><c:serLines/></c:ofPieChart>"#,
    );
}

pub(super) fn write_doughnut_chart(out: &mut String, chart: &Chart, exploded: bool) {
    out.push_str(r#"<c:doughnutChart><c:varyColors val="1"/>"#);
    for (index, series) in chart.series.iter().take(1).enumerate() {
        out.push_str(&format!(
            r#"<c:ser><c:idx val="{index}"/><c:order val="{index}"/><c:tx><c:v>{}</c:v></c:tx>"#,
            esc_text(&series.name)
        ));
        if exploded {
            out.push_str(r#"<c:explosion val="25"/>"#);
        }
        write_chart_categories(out, &chart.categories);
        write_chart_values(out, &series.values);
        out.push_str("</c:ser>");
    }
    out.push_str(r#"<c:firstSliceAng val="0"/><c:holeSize val="50"/></c:doughnutChart>"#);
}

pub(super) fn write_surface_chart(
    out: &mut String,
    chart: &Chart,
    cat_axis_id: u32,
    val_axis_id: u32,
    ser_axis_id: u32,
) {
    let wireframe = u8::from(chart.wireframe);
    out.push_str(&format!(
        r#"<c:surfaceChart><c:wireframe val="{wireframe}"/>"#
    ));
    for (index, series) in chart.series.iter().enumerate() {
        out.push_str(&format!(
            r#"<c:ser><c:idx val="{index}"/><c:order val="{index}"/><c:tx><c:v>{}</c:v></c:tx>"#,
            esc_text(&series.name)
        ));
        write_chart_categories(out, &chart.categories);
        write_chart_values(out, &series.values);
        out.push_str("</c:ser>");
    }
    out.push_str(&format!(
        r#"<c:bandFmts/><c:axId val="{cat_axis_id}"/><c:axId val="{val_axis_id}"/><c:axId val="{ser_axis_id}"/></c:surfaceChart>"#
    ));
}

pub(super) fn write_surface_3d_chart(
    out: &mut String,
    chart: &Chart,
    cat_axis_id: u32,
    val_axis_id: u32,
    ser_axis_id: u32,
) {
    let wireframe = u8::from(chart.wireframe);
    out.push_str(&format!(
        r#"<c:surface3DChart><c:wireframe val="{wireframe}"/>"#
    ));
    for (index, series) in chart.series.iter().enumerate() {
        out.push_str(&format!(
            r#"<c:ser><c:idx val="{index}"/><c:order val="{index}"/><c:tx><c:v>{}</c:v></c:tx>"#,
            esc_text(&series.name)
        ));
        write_chart_categories(out, &chart.categories);
        write_chart_values(out, &series.values);
        out.push_str("</c:ser>");
    }
    out.push_str(&format!(
        r#"<c:bandFmts/><c:axId val="{cat_axis_id}"/><c:axId val="{val_axis_id}"/><c:axId val="{ser_axis_id}"/></c:surface3DChart>"#
    ));
}

pub(super) fn write_stock_chart(
    out: &mut String,
    chart: &Chart,
    cat_axis_id: u32,
    val_axis_id: u32,
    up_down_bars: bool,
) {
    out.push_str(r#"<c:stockChart>"#);
    for (index, series) in chart.series.iter().enumerate() {
        out.push_str(&format!(
            r#"<c:ser><c:idx val="{index}"/><c:order val="{index}"/><c:tx><c:v>{}</c:v></c:tx>"#,
            esc_text(&series.name)
        ));
        write_chart_categories(out, &chart.categories);
        write_chart_values(out, &series.values);
        out.push_str("</c:ser>");
    }
    let up_down_bars_xml = if up_down_bars {
        r#"<c:upDownBars><c:gapWidth val="150"/></c:upDownBars>"#
    } else {
        ""
    };
    out.push_str(&format!(
        r#"<c:hiLowLines/>{up_down_bars_xml}<c:axId val="{cat_axis_id}"/><c:axId val="{val_axis_id}"/></c:stockChart>"#
    ));
}

pub(super) fn write_chart_categories(out: &mut String, categories: &[String]) {
    out.push_str(&format!(
        r#"<c:cat><c:strLit><c:ptCount val="{}"/>"#,
        categories.len()
    ));
    for (index, category) in categories.iter().enumerate() {
        out.push_str(&format!(
            r#"<c:pt idx="{index}"><c:v>{}</c:v></c:pt>"#,
            esc_text(category)
        ));
    }
    out.push_str("</c:strLit></c:cat>");
}

pub(super) fn write_chart_values(out: &mut String, values: &[f64]) {
    out.push_str(&format!(
        r#"<c:val><c:numLit><c:formatCode>General</c:formatCode><c:ptCount val="{}"/>"#,
        values.len()
    ));
    for (index, value) in values.iter().enumerate() {
        out.push_str(&format!(
            r#"<c:pt idx="{index}"><c:v>{}</c:v></c:pt>"#,
            format_chart_number(*value)
        ));
    }
    out.push_str("</c:numLit></c:val>");
}

pub(super) fn write_chart_x_values(out: &mut String, count: usize) {
    out.push_str(&format!(
        r#"<c:xVal><c:numLit><c:formatCode>General</c:formatCode><c:ptCount val="{count}"/>"#
    ));
    for index in 0..count {
        out.push_str(&format!(
            r#"<c:pt idx="{index}"><c:v>{}</c:v></c:pt>"#,
            format_chart_number((index + 1) as f64)
        ));
    }
    out.push_str("</c:numLit></c:xVal>");
}

pub(super) fn write_chart_y_values(out: &mut String, values: &[f64]) {
    out.push_str(&format!(
        r#"<c:yVal><c:numLit><c:formatCode>General</c:formatCode><c:ptCount val="{}"/>"#,
        values.len()
    ));
    for (index, value) in values.iter().enumerate() {
        out.push_str(&format!(
            r#"<c:pt idx="{index}"><c:v>{}</c:v></c:pt>"#,
            format_chart_number(*value)
        ));
    }
    out.push_str("</c:numLit></c:yVal>");
}

pub(super) fn write_chart_bubble_sizes(out: &mut String, series: &ChartSeries, count: usize) {
    out.push_str(&format!(
        r#"<c:bubbleSize><c:numLit><c:formatCode>General</c:formatCode><c:ptCount val="{count}"/>"#
    ));
    for index in 0..count {
        let size = series.bubble_sizes.get(index).copied().unwrap_or(1.0);
        out.push_str(&format!(
            r#"<c:pt idx="{index}"><c:v>{}</c:v></c:pt>"#,
            format_chart_number(size)
        ));
    }
    out.push_str("</c:numLit></c:bubbleSize>");
}

pub(super) fn format_chart_number(value: f64) -> String {
    if value.is_finite() {
        value.to_string()
    } else {
        "0".to_string()
    }
}

pub(super) fn write_chart_axes(
    out: &mut String,
    kind: ChartKind,
    cat_axis_id: u32,
    val_axis_id: u32,
) {
    let (cat_pos, val_pos) = match kind {
        ChartKind::Bar
        | ChartKind::StackedBar
        | ChartKind::PercentStackedBar
        | ChartKind::Bar3D
        | ChartKind::StackedBar3D
        | ChartKind::PercentStackedBar3D => ("l", "b"),
        ChartKind::Column
        | ChartKind::StackedColumn
        | ChartKind::PercentStackedColumn
        | ChartKind::Column3D
        | ChartKind::StackedColumn3D
        | ChartKind::PercentStackedColumn3D
        | ChartKind::Line
        | ChartKind::LineNoMarkers
        | ChartKind::SmoothLine
        | ChartKind::StackedLine
        | ChartKind::PercentStackedLine
        | ChartKind::Line3D
        | ChartKind::Area
        | ChartKind::StackedArea
        | ChartKind::PercentStackedArea
        | ChartKind::Area3D
        | ChartKind::StackedArea3D
        | ChartKind::PercentStackedArea3D
        | ChartKind::Radar
        | ChartKind::RadarWithMarkers
        | ChartKind::FilledRadar => ("b", "l"),
        ChartKind::Scatter
        | ChartKind::ScatterMarkers
        | ChartKind::ScatterLines
        | ChartKind::ScatterSmooth
        | ChartKind::ScatterSmoothNoMarkers
        | ChartKind::Bubble
        | ChartKind::Bubble3D
        | ChartKind::Pie
        | ChartKind::ExplodedPie
        | ChartKind::Pie3D
        | ChartKind::ExplodedPie3D
        | ChartKind::PieOfPie
        | ChartKind::BarOfPie
        | ChartKind::Doughnut
        | ChartKind::ExplodedDoughnut
        | ChartKind::Surface
        | ChartKind::Surface3D
        | ChartKind::StockHighLowClose
        | ChartKind::Stock
        | ChartKind::Waterfall
        | ChartKind::Treemap
        | ChartKind::Sunburst
        | ChartKind::Histogram
        | ChartKind::BoxWhisker
        | ChartKind::Funnel => ("b", "l"),
    };
    out.push_str(&format!(
        concat!(
            r#"<c:catAx><c:axId val="{cat_axis_id}"/>"#,
            r#"<c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/>"#,
            r#"<c:axPos val="{cat_pos}"/><c:majorTickMark val="none"/><c:minorTickMark val="none"/>"#,
            r#"<c:tickLblPos val="nextTo"/><c:crossAx val="{val_axis_id}"/>"#,
            r#"<c:crosses val="autoZero"/><c:auto val="1"/><c:lblAlgn val="ctr"/>"#,
            r#"<c:lblOffset val="100"/></c:catAx>"#
        ),
        cat_axis_id = cat_axis_id,
        val_axis_id = val_axis_id,
        cat_pos = cat_pos
    ));
    out.push_str(&format!(
        concat!(
            r#"<c:valAx><c:axId val="{val_axis_id}"/>"#,
            r#"<c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/>"#,
            r#"<c:axPos val="{val_pos}"/><c:majorGridlines/><c:numFmt formatCode="General" sourceLinked="1"/>"#,
            r#"<c:majorTickMark val="out"/><c:minorTickMark val="none"/>"#,
            r#"<c:tickLblPos val="nextTo"/><c:crossAx val="{cat_axis_id}"/>"#,
            r#"<c:crosses val="autoZero"/><c:crossBetween val="between"/></c:valAx>"#
        ),
        cat_axis_id = cat_axis_id,
        val_axis_id = val_axis_id,
        val_pos = val_pos
    ));
}

pub(super) fn write_surface_axes(
    out: &mut String,
    cat_axis_id: u32,
    val_axis_id: u32,
    ser_axis_id: u32,
) {
    write_chart_axes(out, ChartKind::Surface, cat_axis_id, val_axis_id);
    out.push_str(&format!(
        concat!(
            r#"<c:serAx><c:axId val="{ser_axis_id}"/>"#,
            r#"<c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/>"#,
            r#"<c:axPos val="r"/><c:majorTickMark val="none"/><c:minorTickMark val="none"/>"#,
            r#"<c:tickLblPos val="nextTo"/><c:crossAx val="{val_axis_id}"/>"#,
            r#"<c:crosses val="autoZero"/></c:serAx>"#
        ),
        ser_axis_id = ser_axis_id,
        val_axis_id = val_axis_id
    ));
}

pub(super) fn write_scatter_axes(out: &mut String, x_axis_id: u32, y_axis_id: u32) {
    out.push_str(&format!(
        concat!(
            r#"<c:valAx><c:axId val="{x_axis_id}"/>"#,
            r#"<c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/>"#,
            r#"<c:axPos val="b"/><c:numFmt formatCode="General" sourceLinked="1"/>"#,
            r#"<c:majorTickMark val="out"/><c:minorTickMark val="none"/>"#,
            r#"<c:tickLblPos val="nextTo"/><c:crossAx val="{y_axis_id}"/>"#,
            r#"<c:crosses val="autoZero"/><c:crossBetween val="between"/></c:valAx>"#
        ),
        x_axis_id = x_axis_id,
        y_axis_id = y_axis_id
    ));
    out.push_str(&format!(
        concat!(
            r#"<c:valAx><c:axId val="{y_axis_id}"/>"#,
            r#"<c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/>"#,
            r#"<c:axPos val="l"/><c:majorGridlines/><c:numFmt formatCode="General" sourceLinked="1"/>"#,
            r#"<c:majorTickMark val="out"/><c:minorTickMark val="none"/>"#,
            r#"<c:tickLblPos val="nextTo"/><c:crossAx val="{x_axis_id}"/>"#,
            r#"<c:crosses val="autoZero"/><c:crossBetween val="between"/></c:valAx>"#
        ),
        x_axis_id = x_axis_id,
        y_axis_id = y_axis_id
    ));
}

pub(super) fn needs_xml_space(text: &str) -> bool {
    text != text.trim_matches([' ', '\t', '\n', '\r'])
}
