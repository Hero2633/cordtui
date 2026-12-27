//! 只从经审查的版本组合中给出升级建议。CI 产生证据，不写入推荐表。
use crate::release::Version;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compatibility {
    Pending,
    Verified,
    Incompatible {
        reason: Regression,
        required: &'static str,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Regression {
    Protocol,
    Startup,
    Configuration,
}

struct Combination {
    client: &'static str,
    kernel: &'static str,
    arch: &'static str,
    result: Compatibility,
}

// 每条记录须在 docs/compatibility.md 中列出同架构、同版本的验证范围。
const MATRIX: &[Combination] = &[
    Combination {
        client: "0.1.2",
        kernel: "v0.1.1+3",
        arch: "x86_64",
        result: Compatibility::Verified,
    },
    Combination {
        client: "0.1.3",
        kernel: "v0.1.1+3",
        arch: "x86_64",
        result: Compatibility::Verified,
    },
    Combination {
        client: "0.1.3",
        kernel: "v0.1.1+3",
        arch: "aarch64",
        result: Compatibility::Verified,
    },
    Combination {
        client: "0.1.4",
        kernel: "v0.1.1+3",
        arch: "x86_64",
        result: Compatibility::Verified,
    },
    Combination {
        client: "0.1.4",
        kernel: "v0.1.1+3",
        arch: "aarch64",
        result: Compatibility::Verified,
    },
];

pub fn lookup(client: &str, kernel: &str, arch: &str) -> Compatibility {
    find(MATRIX, client, kernel, arch)
}

fn find(matrix: &[Combination], client: &str, kernel: &str, arch: &str) -> Compatibility {
    let (Some(app), Some(core)) = (Version::parse(client), Version::parse(kernel)) else {
        return Compatibility::Pending;
    };
    matrix
        .iter()
        .find(|entry| {
            entry.arch == arch
                && Version::parse(entry.client) == Some(app)
                && Version::parse(entry.kernel) == Some(core)
        })
        .map_or(Compatibility::Pending, |entry| entry.result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evidence_is_specific_to_both_versions_and_the_tested_architecture() {
        assert_eq!(
            lookup("v0.1.2", "0.1.1%2B3", "x86_64"),
            Compatibility::Verified
        );
        for arch in ["x86_64", "aarch64"] {
            assert_eq!(lookup("0.1.4", "v0.1.1+3", arch), Compatibility::Verified);
            assert_eq!(lookup("0.1.3", "v0.1.1+3", arch), Compatibility::Verified);
        }
        for (app, core, arch) in [
            ("0.1.2", "0.1.1+3", "aarch64"),
            ("0.1.3", "0.1.1+2", "x86_64"),
            ("0.1.3", "0.1.1+4", "aarch64"),
            ("0.1.3", "0.1.1+3", "riscv64"),
            ("0.1.2", "0.1.1+4", "x86_64"),
            ("0.1.2", "0.1.1", "x86_64"),
            ("0.1.2", "0.1.1+3", "riscv64"),
            ("0.2.1", "0.1.1+3", "x86_64"),
        ] {
            assert_eq!(lookup(app, core, arch), Compatibility::Pending);
        }
    }

    #[test]
    fn a_known_regression_includes_a_required_combination() {
        let result = Compatibility::Incompatible {
            reason: Regression::Protocol,
            required: "v1.0.1",
        };
        let matrix = [Combination {
            client: "1.0.0",
            kernel: "v2.0.1",
            arch: "aarch64",
            result,
        }];
        assert_eq!(find(&matrix, "1.0.0", "v2.0.1", "aarch64"), result);
        assert_eq!(
            find(&matrix, "1.0.0", "v2.0.1", "x86_64"),
            Compatibility::Pending
        );
    }
}
