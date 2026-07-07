//! 元数据修改：把模板里的拍摄信息（Make/Model/软件/镜头/时间/版权等）
//! 写入已压缩的 JPEG，使手机相册能识别（如"iPhone 拍摄"效果）。

use little_exif::exif_tag::ExifTag;
use little_exif::metadata::Metadata;
use serde::Deserialize;
use std::path::Path;

/// 前端传入的一套元数据字段（空字段不写）。
#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct MetaTemplate {
    pub make: Option<String>,
    pub model: Option<String>,
    pub software: Option<String>,
    pub lens_make: Option<String>,
    pub lens_model: Option<String>,
    pub artist: Option<String>,
    pub copyright: Option<String>,
    pub description: Option<String>,
    pub datetime: Option<String>, // "YYYY:MM:DD HH:MM:SS"
}

impl MetaTemplate {
    /// 是否有任一字段需要写入
    fn is_empty(&self) -> bool {
        self.make.is_none()
            && self.model.is_none()
            && self.software.is_none()
            && self.lens_make.is_none()
            && self.lens_model.is_none()
            && self.artist.is_none()
            && self.copyright.is_none()
            && self.description.is_none()
            && self.datetime.is_none()
    }
}

fn non_empty(v: &Option<String>) -> Option<String> {
    v.as_ref().filter(|s| !s.trim().is_empty()).cloned()
}

/// 将模板写入已存在的 JPEG 文件（就地注入 EXIF）。
pub fn write_to_jpeg(path: &Path, tpl: &MetaTemplate) -> Result<(), String> {
    if tpl.is_empty() {
        return Ok(());
    }
    let mut meta = Metadata::new();
    if let Some(v) = non_empty(&tpl.make) {
        meta.set_tag(ExifTag::Make(v));
    }
    if let Some(v) = non_empty(&tpl.model) {
        meta.set_tag(ExifTag::Model(v));
    }
    if let Some(v) = non_empty(&tpl.software) {
        meta.set_tag(ExifTag::Software(v));
    }
    if let Some(v) = non_empty(&tpl.lens_make) {
        meta.set_tag(ExifTag::LensMake(v));
    }
    if let Some(v) = non_empty(&tpl.lens_model) {
        meta.set_tag(ExifTag::LensModel(v));
    }
    if let Some(v) = non_empty(&tpl.artist) {
        meta.set_tag(ExifTag::Artist(v));
    }
    if let Some(v) = non_empty(&tpl.copyright) {
        meta.set_tag(ExifTag::Copyright(v));
    }
    if let Some(v) = non_empty(&tpl.description) {
        meta.set_tag(ExifTag::ImageDescription(v));
    }
    if let Some(v) = non_empty(&tpl.datetime) {
        meta.set_tag(ExifTag::DateTimeOriginal(v.clone()));
        meta.set_tag(ExifTag::CreateDate(v.clone()));
        meta.set_tag(ExifTag::ModifyDate(v));
    }
    meta.write_to_file(path).map_err(|e| e.to_string())
}
