//! 组件组织模型：
//! - `AddonFolder`: 树状文件夹（支持任意嵌套、普通/单选互斥/随机单选/联动模式）
//! - `Bundle`: 战役/地图多包物理整合（支持 `locked` 保护与跨分包地图/封面聚合，作为树内原子单元协同工作）
//! - `TrackedCollection`: 上游工坊合集追踪（支持一键导入为文件夹）
//! - `LoadoutProfile`: 跨文件夹一键启用预设

mod auto_bundles;
mod candidate;
mod clustering;
mod folders;
mod manage;
mod parsing;
mod partition;

#[cfg(test)]
mod tests;

pub use auto_bundles::{
    create_manual_bundle, delete_bundle, rebuild_auto_bundles, set_bundle_locked,
};
pub use folders::{
    delete_folder, import_collection_to_folder, move_addons_to_folder, move_folder, save_folder,
    set_folder_addons,
};
pub(crate) use folders::{
    execute_folder_toggle_plan, plan_roll_random_folder, plan_toggle_addons_in_folder,
    plan_toggle_folder, FolderTogglePlan,
};
pub(crate) use manage::apply_profile_checked;
pub use manage::{
    apply_profile, delete_profile, save_profile, track_workshop_collection,
    untrack_workshop_collection,
};
