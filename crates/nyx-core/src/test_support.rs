use std::fmt::Debug;

/// Runs `subject` on each input in `rows`, adding the output to a list of failures if it is not as expected.
///
/// If there are any failures, panics with a table of all failures, and their accompanying expected/actual pairs.
#[track_caller]
pub(crate) fn table_test<Input, Expected>(
    rows: &[(Input, Expected)],
    subject: impl Fn(&Input) -> Expected,
) where
    Input: Debug,
    Expected: Debug + PartialEq,
{
    let failures: Vec<String> = rows
        .iter()
        .enumerate()
        .filter_map(|(i, (input, expected))| {
            let actual = subject(input);
            (actual != *expected).then(|| {
                format!("Row {i}: {input:#x?}\n expected {expected:#x?}\n actual {actual:#x?}\n")
            })
        })
        .collect();
    assert!(
        failures.is_empty(),
        "{} of {} test rows failed:\n{}",
        failures.len(),
        rows.len(),
        failures.join("~~~~~~~~~~\n")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passing_tests_do_not_panic() {
        table_test(&[(1, 2), (2, 3)], |&x| x + 1);
    }

    #[test]
    #[should_panic(expected = "2 of 3")]
    fn failing_tests_report_every_error() {
        table_test(&[(1, 3), (2, 4), (3, 4)], |&x| x + 1);
    }
}
