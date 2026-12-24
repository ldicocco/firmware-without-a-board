//! The history tab: the last hour of the temperature and the supply current on one
//! chart, each against its own scale.

use ch17_lab_model::{HOUR, History, Quantity, Readings};
use oxivgl::style::{Selector, Style};
use oxivgl::widgets::{
    Align, Chart, ChartAxis, ChartSeries, ChartType, ChartUpdateMode, Child, Label,
    Obj, Part, Scale, ScaleMode, WidgetError,
};

use crate::theme::{BLUE, ORANGE, Theme, color};

// ANCHOR: ranges
/// The chart's two axes: tenths of a degree on the left, mA on the right. The
/// left scale labels the same span in whole degrees.
const DEGREES: (i32, i32) = (150, 350);
const DEGREE_LABELS: (i32, i32) = (15, 35);
const MILLIAMPS: (i32, i32) = (0, 600);
const SIZE: (i32, i32) = (360, 330);

/// A reading as the chart's two series take it.
fn points(readings: &Readings) -> (i32, i32) {
    (
        readings[Quantity::Temperature] / 10,
        readings[Quantity::Current] / 100,
    )
}
// ANCHOR_END: ranges

pub struct HistoryTab {
    chart: Chart<'static>,
    temperature: ChartSeries,
    current: ChartSeries,
}

impl HistoryTab {
    // ANCHOR: create
    pub fn new(
        page: &Obj<'static>,
        theme: &Theme,
        history: &History<HOUR>,
    ) -> Result<Self, WidgetError> {
        let chart = Chart::new(page)?;
        chart.size(SIZE.0, SIZE.1).align(Align::TopMid, 0, 14);
        chart.add_style(&theme.chart, Selector::DEFAULT);
        chart
            .set_type(ChartType::Line)
            .set_point_count(u32::try_from(HOUR).unwrap_or(60))
            .set_update_mode(ChartUpdateMode::Shift)
            .set_div_line_count(5, 7)
            .set_axis_range(ChartAxis::PrimaryY, DEGREES.0, DEGREES.1)
            .set_axis_range(ChartAxis::SecondaryY, MILLIAMPS.0, MILLIAMPS.1);
        chart.add_style(&theme.no_points, Part::Indicator);
        let temperature = chart.add_series(color(BLUE), ChartAxis::PrimaryY);
        let current = chart.add_series(color(ORANGE), ChartAxis::SecondaryY);
        for readings in history.iter() {
            let (t, c) = points(readings);
            chart
                .set_next_value(&temperature, t)
                .set_next_value(&current, c);
        }

        scale(
            page,
            &chart,
            ScaleMode::VerticalLeft,
            DEGREE_LABELS,
            BLUE,
            theme,
        )?;
        scale(
            page,
            &chart,
            ScaleMode::VerticalRight,
            MILLIAMPS,
            ORANGE,
            theme,
        )?;
        legend(page, "Temperature, °C", BLUE, Align::BottomLeft)?;
        legend(page, "Supply current, mA", ORANGE, Align::BottomRight)?;
        Ok(Self {
            chart,
            temperature,
            current,
        })
    }
    // ANCHOR_END: create

    // ANCHOR: push
    /// Shifts one minute in on the right; the oldest falls off the left.
    pub fn push(&self, readings: &Readings) {
        let (t, c) = points(readings);
        self.chart
            .set_next_value(&self.temperature, t)
            .set_next_value(&self.current, c);
    }
    // ANCHOR_END: push
}

/// A scale beside the chart, as tall as it, labeled in `color`.
fn scale(
    page: &Obj<'static>,
    chart: &Chart<'static>,
    mode: ScaleMode,
    (low, high): (i32, i32),
    hex: u32,
    theme: &Theme,
) -> Result<(), WidgetError> {
    let scale = Child::new(Scale::new(page)?);
    scale.set_mode(mode).set_range(low, high);
    scale
        .set_total_tick_count(9)
        .set_major_tick_every(2)
        .set_label_show(true);
    scale.size(40, SIZE.1);
    let (side, x) = match mode {
        ScaleMode::VerticalLeft => (Align::OutLeftMid, -4),
        _ => (Align::OutRightMid, 4),
    };
    scale.align_to(chart, side, x, 0);
    // A label style per scale: the scales differ only in color.
    let labels = Style::new(|s| {
        s.text_color(color(hex));
    });
    scale.add_style(&labels, Part::Indicator);
    scale.add_style(&theme.dim, Part::Items);
    Ok(())
}

fn legend(
    page: &Obj<'static>,
    text: &str,
    hex: u32,
    align: Align,
) -> Result<(), WidgetError> {
    let label = Child::new(Label::new(page)?);
    let colored = Style::new(|s| {
        s.text_color(color(hex));
    });
    label.text(text).add_style(&colored, Selector::DEFAULT);
    label.align(align, 0, 0);
    Ok(())
}
