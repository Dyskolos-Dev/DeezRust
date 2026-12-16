//! Whether the Internet connection is metered (a phone's hotspot, a data plan…).

#[cfg(windows)]
pub fn is_metered() -> bool {
    use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};
    let ask = || -> windows::core::Result<bool> {
        let cost = NetworkInformation::GetInternetConnectionProfile()?.GetConnectionCost()?;
        let kind = cost.NetworkCostType()?;
        Ok(kind == NetworkCostType::Fixed
            || kind == NetworkCostType::Variable
            || cost.Roaming()?
            || cost.OverDataLimit()?)
    };
    // There is no profile without a connection.
    ask().unwrap_or(false)
}

#[cfg(not(windows))]
pub fn is_metered() -> bool {
    false
}
