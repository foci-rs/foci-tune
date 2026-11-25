use foci_tune::config_block::render;
use foci_tune::model::{Filters, Gains};

const GAINS: Gains = Gains {
    velocity_p: 841,
    velocity_i: 618,
    position_p: 141,
    position_i: 0,
};

const NO_FILTERS: Filters = Filters {
    velocity_hz: 0,
    torque_hz: 0,
    position_hz: 0,
    flux_hz: 0,
};

#[test]
fn renders_raw_values_with_the_p_gains_in_q8_8_comments() {
    let block = render("stepper_x", &GAINS, &NO_FILTERS);

    assert_eq!(
        block,
        "[foci stepper_x]\n\
         pid_velocity_p: 841      # 3.285 Q8.8\n\
         pid_velocity_i: 618\n\
         pid_position_p: 141      # 0.551 Q8.8\n\
         pid_position_i: 0\n\
         velocity_filter_hz: 0\n\
         torque_filter_hz: 0\n\
         position_filter_hz: 0\n\
         flux_filter_hz: 0\n"
    );
}
