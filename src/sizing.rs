/// Choose a client layout size independently of the size used to display its buffer.
pub(crate) fn configure_size(
    requested: (i32, i32),
    minimum: (i32, i32),
    maximum: (i32, i32),
    output: (i32, i32),
) -> (i32, i32) {
    fn axis(requested: i32, minimum: i32, maximum: i32, output: i32) -> i32 {
        let minimum = minimum.max(1);
        let cap = output.max(1).saturating_mul(2);
        let maximum = if maximum > 0 { maximum.min(cap) } else { cap };
        requested.max(1).min(maximum).max(minimum)
    }
    (
        axis(requested.0, minimum.0, maximum.0, output.0),
        axis(requested.1, minimum.1, maximum.1, output.1),
    )
}

#[cfg(test)]
mod tests {
    use super::configure_size;

    #[test]
    fn minimum_takes_precedence_over_the_output_layout_cap() {
        assert_eq!(
            configure_size((9000, 9000), (3000, 2000), (0, 0), (1000, 800)),
            (3000, 2000)
        );
        assert_eq!(
            configure_size((20, 10), (80, 28), (0, 0), (1000, 800)),
            (80, 28)
        );
    }

    #[test]
    fn each_nonzero_maximum_limits_its_own_axis() {
        assert_eq!(
            configure_size((1500, 1200), (80, 28), (600, 0), (1000, 800)),
            (600, 1200)
        );
        assert_eq!(
            configure_size((1500, 1200), (80, 28), (0, 400), (1000, 800)),
            (1500, 400)
        );
        assert_eq!(
            configure_size((9000, 9000), (80, 28), (0, 0), (1000, 800)),
            (2000, 1600)
        );
    }

    #[test]
    fn inconsistent_client_bounds_keep_the_minimum() {
        assert_eq!(
            configure_size((200, 200), (400, 500), (100, 300), (1000, 800)),
            (400, 500)
        );
    }

    #[test]
    fn invalid_dimensions_are_positive_and_do_not_overflow() {
        assert_eq!(configure_size((-1, 0), (0, -1), (0, -1), (0, -1)), (1, 1));
        assert_eq!(
            configure_size((i32::MAX, i32::MAX), (1, 1), (0, 0), (i32::MAX, i32::MAX)),
            (i32::MAX, i32::MAX)
        );
    }
}
