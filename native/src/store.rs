use crate::{
    http::{self, Proxy},
    products,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{SecondsFormat, TimeDelta, Utc};
use roxmltree::{Document, Node};
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap},
    io,
};
use url::Url;
use windows::Win32::System::Com::CoCreateGuid;

const CLIENT: &str = "http://www.microsoft.com/SoftwareDistribution/Server/ClientWebService";
const PRIMARY: &str = "https://fe3.delivery.mp.microsoft.com/ClientWebService/client.asmx";
const FALLBACK: &str = "https://fe3cr.delivery.mp.microsoft.com/ClientWebService/client.asmx";
const CALLER: &str = "E:Interactive=1&amp;IsSeeker=0&amp;Acquisition=1&amp;SheddingAware=1&amp;Id=Acquisition%3BMicrosoft.WindowsStore_8wekyb3d8bbwe";
const AGENT: &str = "Windows-Update-Agent/10.0.10011.16384 Client-Protocol/2.50";

#[derive(Clone, Debug, PartialEq)]
pub struct StoreAsset {
    endpoint: &'static str,
    update: String,
    revision: u32,
    pub full_name: String,
    pub version: [u16; 4],
    pub bundle: bool,
    pub exact_arch: bool,
    pub size: u64,
    pub digest: String,
    pub digest_bytes: Vec<u8>,
}

fn device() -> String {
    let arch = if cfg!(target_arch = "aarch64") {
        "ARM64"
    } else {
        "AMD64"
    };
    format!(
        "E:BranchReadinessLevel=CB&amp;CurrentBranch=rs4_release&amp;OSArchitecture={arch}&amp;FlightRing=Retail&amp;AttrDataVer=57&amp;InstallLanguage=en-US&amp;OSUILocale=en-US&amp;InstallationType=Client&amp;FlightingBranchName=&amp;Version_RS5=10&amp;UpgEx_RS5=Green&amp;GStatus_RS5=2&amp;CTAC_RS5=Not%20Found&amp;IsDeviceRetailDemo=0&amp;IsFlightingEnabled=0&amp;DefaultUserRegion=244&amp;WuClientVer=1023&amp;DataVer_RS5=1942"
    )
}

fn error(message: &str) -> io::Error {
    io::Error::other(message)
}
fn url(value: &str) -> io::Result<Url> {
    Url::parse(value).map_err(io::Error::other)
}
fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn guid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if [8, 13, 18, 23].contains(&index) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

fn soap(endpoint: &str, action: &str, body: &str) -> io::Result<String> {
    let id = unsafe { CoCreateGuid() }.map_err(io::Error::other)?;
    let now = Utc::now();
    let created = now.to_rfc3339_opts(SecondsFormat::Millis, true);
    let expires = (now + TimeDelta::minutes(5)).to_rfc3339_opts(SecondsFormat::Millis, true);
    let envelope = format!(
        r#"<s:Envelope xmlns:a="http://www.w3.org/2005/08/addressing" xmlns:s="http://www.w3.org/2003/05/soap-envelope"><s:Header><a:Action s:mustUnderstand="1">{CLIENT}/{action}</a:Action><a:MessageID>urn:uuid:{id:?}</a:MessageID><a:To s:mustUnderstand="1">{endpoint}</a:To><o:Security s:mustUnderstand="1" xmlns:o="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-secext-1.0.xsd"><Timestamp xmlns="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd"><Created>{created}</Created><Expires>{expires}</Expires></Timestamp><wuws:WindowsUpdateTicketsToken wsu:id="ClientMSA" xmlns:wsu="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd" xmlns:wuws="http://schemas.microsoft.com/msus/2014/10/WindowsUpdateAuthorization"><TicketType Name="MSA" Version="1.0" Policy="MBI_SSL"></TicketType></wuws:WindowsUpdateTicketsToken></o:Security></s:Header><s:Body>{body}</s:Body></s:Envelope>"#
    );
    let endpoint = url(endpoint)?;
    let query = || {
        http::request(
            &endpoint,
            "POST",
            AGENT,
            Proxy::Direct,
            "Content-Type: application/soap+xml; charset=utf-8\r\n",
            envelope.as_bytes(),
        )
        .and_then(|response| response.into_body(16 * 1024 * 1024))
    };
    let bytes = query()
        .or_else(|error| {
            if matches!(error.raw_os_error(), Some(12002 | 12029 | 12030 | 12152)) {
                query()
            } else {
                Err(error)
            }
        })
        .map_err(|issue| io::Error::other(format!("Microsoft {action}: {issue}")))?;
    String::from_utf8(bytes).map_err(io::Error::other)
}

fn parse(xml: &str) -> io::Result<Document<'_>> {
    Document::parse(xml).map_err(|_| error("微软分发 XML 格式无效"))
}

fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<&'a str> {
    node.children().find(|node| node.has_tag_name(name))?.text()
}

fn cookie(endpoint: &str) -> io::Result<String> {
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    let response = soap(
        endpoint,
        "GetCookie",
        &format!(
            r#"<GetCookie xmlns="{CLIENT}"><oldCookie/><lastChange>2015-10-21T17:01:07.1472913Z</lastChange><currentTime>{now}</currentTime><protocolVersion>2.50</protocolVersion></GetCookie>"#
        ),
    )?;
    parse(&response)?
        .descendants()
        .find(|node| node.has_tag_name("EncryptedData"))
        .and_then(|node| node.text())
        .map(str::to_owned)
        .ok_or_else(|| error("微软分发服务未返回访问票据"))
}

fn find_category(value: &Value) -> Option<&str> {
    if let Some(id) = value
        .get("WuCategoryId")
        .and_then(Value::as_str)
        .filter(|id| guid(id))
    {
        return Some(id);
    }
    match value {
        Value::Object(tree) => tree.values().find_map(find_category),
        Value::Array(tree) => tree.iter().find_map(find_category),
        _ => None,
    }
}

fn category(product: usize) -> String {
    let (id, fallback) = match product {
        0 => ("9PLM9XGG6VKS", "fdf7dba1-a7bc-4592-ad8e-04aa3b974675"),
        2 => ("9P6K58THS811", "4a6b0974-ca0c-4154-8da2-8166c30c009c"),
        3 => ("9PJSDV0VPK04", "98b94e11-5303-4222-8c4b-8e039b5f9d31"),
        4 => ("9PPFK9B2FP5M", "20729fd0-dc58-4125-b374-faf14ca9675a"),
        _ => unreachable!(),
    };
    ["US", "CN"].into_iter().find_map(|market| {
        let endpoint = url(&format!("https://displaycatalog.mp.microsoft.com/v7.0/products/{id}?market={market}&languages=zh-cn,en-us&fieldsTemplate=Details")).ok()?;
        let body = http::request(&endpoint, "GET", AGENT, Proxy::Direct, "", &[]).ok()?.into_body(4 * 1024 * 1024).ok()?;
        find_category(&serde_json::from_slice(&body).ok()?).map(str::to_owned)
    }).unwrap_or_else(|| fallback.to_owned())
}

pub fn discover(product: usize) -> io::Result<StoreAsset> {
    let category = category(product);
    let (endpoint, mut cookie) = cookie(PRIMARY)
        .map(|value| (PRIMARY, value))
        .or_else(|_| cookie(FALLBACK).map(|value| (FALLBACK, value)))?;
    let mut revisions = BTreeSet::new();
    let mut candidates = HashMap::new();
    let dev = device();
    for _ in 0..12 {
        let previous = revisions.len();
        let ints: String = revisions
            .iter()
            .map(|id| format!("<int>{id}</int>"))
            .collect();
        let ticket = xml(&cookie);
        let body = format!(
            r#"<SyncUpdates xmlns="{CLIENT}"><cookie><Expiration>2044-08-02T20:34:02Z</Expiration><EncryptedData>{ticket}</EncryptedData></cookie><parameters><ExpressQuery>false</ExpressQuery><InstalledNonLeafUpdateIDs>{ints}</InstalledNonLeafUpdateIDs><OtherCachedUpdateIDs/><SkipSoftwareSync>false</SkipSoftwareSync><NeedTwoGroupOutOfScopeUpdates>true</NeedTwoGroupOutOfScopeUpdates><FilterAppCategoryIds><CategoryIdentifier><Id>{category}</Id></CategoryIdentifier></FilterAppCategoryIds><TreatAppCategoryIdsAsInstalled>true</TreatAppCategoryIdsAsInstalled><AlsoPerformRegularSync>false</AlsoPerformRegularSync><ComputerSpec/><ExtendedUpdateInfoParameters><XmlUpdateFragmentTypes><XmlUpdateFragmentType>Extended</XmlUpdateFragmentType><XmlUpdateFragmentType>LocalizedProperties</XmlUpdateFragmentType><XmlUpdateFragmentType>Eula</XmlUpdateFragmentType></XmlUpdateFragmentTypes><Locales><string>en-US</string><string>en</string></Locales></ExtendedUpdateInfoParameters><ClientPreferredLanguages/><ProductsParameters><SyncCurrentVersionOnly>false</SyncCurrentVersionOnly><DeviceAttributes>{dev}</DeviceAttributes><CallerAttributes>{CALLER}</CallerAttributes><Products/></ProductsParameters></parameters></SyncUpdates>"#
        );
        let response = soap(endpoint, "SyncUpdates", &body)?;
        let document = parse(&response)?;
        if let Some(ticket) = document
            .descendants()
            .find(|node| node.has_tag_name("NewCookie"))
            .and_then(|node| child(node, "EncryptedData"))
        {
            cookie = ticket.to_owned();
        }
        collect(
            &document,
            products::family(product),
            endpoint,
            &mut revisions,
            &mut candidates,
        );
        if revisions.len() == previous {
            break;
        }
    }
    candidates
        .into_values()
        .max_by_key(|entry| (entry.version, entry.bundle, entry.exact_arch, entry.size))
        .ok_or_else(|| {
            error("未从微软商店通道获取到公开离线安装包（可能需商店登录或区域受限，请点击「商店页」查看）")
        })
}

fn collect(
    document: &Document<'_>,
    family: &str,
    endpoint: &'static str,
    revisions: &mut BTreeSet<u32>,
    candidates: &mut HashMap<String, StoreAsset>,
) {
    let mut extra: HashMap<u32, String> = HashMap::new();
    for group in document
        .descendants()
        .filter(|node| node.has_tag_name("ExtendedUpdateInfo"))
    {
        for item in group
            .descendants()
            .filter(|node| node.has_tag_name("Update"))
        {
            if let Some((id, fragment)) = child(item, "ID")
                .and_then(|id| id.parse().ok())
                .zip(child(item, "Xml"))
            {
                extra.entry(id).or_default().push_str(fragment);
            }
        }
    }
    for item in document
        .descendants()
        .filter(|node| node.has_tag_name("UpdateInfo"))
    {
        let Some(id) = child(item, "ID").and_then(|id| id.parse().ok()) else {
            continue;
        };
        revisions.insert(id);
        if child(item, "IsLeaf") != Some("true") {
            continue;
        }
        let fragment = format!(
            "<root>{}{}</root>",
            child(item, "Xml").unwrap_or_default(),
            extra.get(&id).map_or("", String::as_str)
        );
        if let Some(asset) = parse(&fragment)
            .ok()
            .and_then(|doc| package(&doc, family, endpoint))
        {
            candidates.insert(asset.full_name.clone(), asset);
        }
    }
}

fn package(document: &Document<'_>, family: &str, endpoint: &'static str) -> Option<StoreAsset> {
    let find = |name| document.descendants().find(|node| node.has_tag_name(name));
    if find("ExtendedProperties").and_then(|n| n.attribute("IsAppxFramework")) == Some("true") {
        return None;
    }
    let identity = find("UpdateIdentity")?;
    let update = identity
        .attribute("UpdateID")
        .filter(|id| guid(id))?
        .to_owned();
    let revision = identity.attribute("RevisionNumber")?.parse().ok()?;
    let main = document
        .descendants()
        .find(|node| {
            node.has_tag_name("AppxPackageInstallData")
                && node.attribute("MainPackage") == Some("true")
        })
        .and_then(|node| node.attribute("PackageFileName"));
    document
        .descendants()
        .filter(|node| node.has_tag_name("File"))
        .find_map(|file| {
            let name = file.attribute("FileName")?;
            let lower = name.to_ascii_lowercase();
            if ![".appx", ".appxbundle", ".msix", ".msixbundle"]
                .iter()
                .any(|ext| lower.ends_with(ext))
                || main.map_or(
                    file.attribute("PatchingType") == Some("DynamicMetadata"),
                    |main| !name.eq_ignore_ascii_case(main),
                )
            {
                return None;
            }
            let full_name = file
                .attribute("InstallerSpecificIdentifier")
                .or_else(|| find("AppxMetadata")?.attribute("PackageMoniker"))?;
            let (package_name, publisher) = family.rsplit_once('_')?;
            let identity: Vec<_> = full_name.split('_').collect();
            if identity.len() != 5
                || !identity[0].eq_ignore_ascii_case(package_name)
                || !identity[4].eq_ignore_ascii_case(publisher)
                || !full_name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-~".contains(&byte))
            {
                return None;
            }
            let arch = identity[2];
            let local = if cfg!(target_arch = "aarch64") {
                "arm64"
            } else {
                "x64"
            };
            if !(arch == local
                || ["x86", "neutral"].contains(&arch)
                || (local == "arm64" && arch == "x64"))
            {
                return None;
            }
            let digest = file.attribute("Digest")?.to_owned();
            let digest_bytes = STANDARD.decode(&digest).ok()?;
            let algorithm = file
                .attribute("DigestAlgorithm")
                .unwrap_or("")
                .to_ascii_lowercase();
            if !matches!(
                (algorithm.as_str(), digest_bytes.len()),
                ("sha1", 20) | ("sha256", 32)
            ) {
                return None;
            }
            Some(StoreAsset {
                endpoint,
                update: update.clone(),
                revision,
                full_name: full_name.to_owned(),
                version: products::package_version(full_name)?,
                bundle: name.ends_with("bundle"),
                exact_arch: arch == local,
                size: file
                    .attribute("Size")?
                    .parse::<u64>()
                    .ok()
                    .filter(|size| *size > 0)?,
                digest,
                digest_bytes,
            })
        })
}

pub fn download_url(asset: &StoreAsset) -> io::Result<Url> {
    let types: String = [
        "FileUrl",
        "FileDecryption",
        "EsrpDecryptionInformation",
        "PiecesHashUrl",
        "BlockMapUrl",
    ]
    .iter()
    .map(|entry| format!("<XmlUpdateFragmentType>{entry}</XmlUpdateFragmentType>"))
    .collect();
    let body = format!(
        r#"<GetExtendedUpdateInfo2 xmlns="{CLIENT}"><updateIDs><UpdateIdentity><UpdateID>{}</UpdateID><RevisionNumber>{}</RevisionNumber></UpdateIdentity></updateIDs><infoTypes>{types}</infoTypes><deviceAttributes>{}</deviceAttributes></GetExtendedUpdateInfo2>"#,
        asset.update,
        asset.revision,
        device()
    );
    let response = soap(
        &format!("{}/secured", asset.endpoint),
        "GetExtendedUpdateInfo2",
        &body,
    )?;
    let document = parse(&response)?;
    let href = document
        .descendants()
        .find(|node| {
            node.has_tag_name("FileLocation")
                && child(*node, "FileDigest") == Some(asset.digest.as_str())
        })
        .and_then(|node| child(node, "Url"))
        .ok_or_else(|| error("分发链接与安装包摘要不匹配"))?;
    let url = url(href)?;
    if !cdn(&url) {
        return Err(io::Error::other(format!(
            "微软安装包链接未通过校验（{} / {}）",
            url.scheme(),
            url.host_str().unwrap_or("无域名")
        )));
    }
    Ok(url)
}

pub fn cdn(url: &Url) -> bool {
    ["http", "https"].contains(&url.scheme()) && delivery_host(url)
}

fn delivery_host(url: &Url) -> bool {
    url.host_str().is_some_and(|host| {
        host == "delivery.mp.microsoft.com"
            || host.ends_with(".delivery.mp.microsoft.com")
            || host == "download.windowsupdate.com"
            || host.ends_with(".download.windowsupdate.com")
    })
}
