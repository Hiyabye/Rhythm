//! The mail services Rhythm can read (user decision, #586 D1). This table is
//! the network policy for mail: an exact host and port per preset, TLS from
//! the first byte (no STARTTLS) and no host a user can type.
use serde::Serialize;

/// How a preset's TLS connection is made ([`super::connect`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tls {
    /// Rustls with `rhythm_sources::tls::public_config` (Mozilla's roots,
    /// standard WebPKI checks) and no ALPN.
    Public,
    /// The Sogang mail server, which offers only TLS 1.2 with 1024-bit DHE:
    /// the OS TLS stack on macOS and Windows, and on Linux an OpenSSL
    /// connection narrowed to that one host and suite.
    Sogang,
}

#[derive(Debug, Serialize)]
pub struct Preset {
    pub id: &'static str,
    /// The Korean name the UI shows.
    pub name: &'static str,
    #[serde(skip)]
    pub host: &'static str,
    #[serde(skip)]
    pub port: u16,
    #[serde(skip)]
    pub tls: Tls,
    /// The address domains this service hosts; the IMAP user name is always
    /// the full address.
    pub domains: &'static [&'static str],
    /// What the password field asks for: an app password or the account's
    /// own password.
    pub password_label: &'static str,
    /// Where to turn IMAP on and make the password, for the add form.
    pub guide: &'static str,
    /// The service's webmail, which the app opens in the OS browser only
    /// when the user asks for it. It is never contacted by the app itself.
    #[serde(skip)]
    pub webmail: &'static str,
    /// What to check after the server refused the login.
    #[serde(skip)]
    pub hint: &'static str,
    /// Where to turn IMAP on, after the server said it is off; none where
    /// the user has no such switch.
    #[serde(skip)]
    pub imap_hint: Option<&'static str>,
}

const APP_PASSWORD: &str = "앱 비밀번호";

pub const PRESETS: &[Preset] = &[
    Preset {
        id: "naver",
        name: "네이버 메일",
        host: "imap.naver.com",
        port: 993,
        tls: Tls::Public,
        domains: &["naver.com"],
        password_label: APP_PASSWORD,
        guide: "네이버 ID의 보안 설정에서 2단계 인증을 켜고 애플리케이션 비밀번호를 만든 뒤, 네이버 메일 환경설정의 POP3/IMAP 설정에서 IMAP/SMTP 사용을 켜 주세요. 비밀번호 칸에는 그 앱 비밀번호를 넣습니다.",
        webmail: "https://mail.naver.com/",
        hint: "네이버에서 만든 앱 비밀번호인지, 메일 환경설정에서 IMAP 사용을 켰는지 확인해 주세요.",
        imap_hint: Some("네이버 메일 환경설정의 POP3/IMAP 설정에서 IMAP/SMTP 사용을 켜 주세요."),
    },
    Preset {
        id: "daum",
        name: "다음 메일",
        host: "imap.daum.net",
        port: 993,
        tls: Tls::Public,
        domains: &["daum.net", "hanmail.net"],
        password_label: APP_PASSWORD,
        guide: "카카오계정에서 2단계 인증을 켜고 앱 비밀번호를 만든 뒤, 다음 메일 환경설정의 IMAP/POP3 설정에서 IMAP 사용을 켜 주세요. 비밀번호 칸에는 그 앱 비밀번호를 넣습니다.",
        webmail: "https://mail.daum.net/",
        hint: "카카오계정에서 만든 앱 비밀번호인지, 메일 환경설정에서 IMAP 사용을 켰는지 확인해 주세요.",
        imap_hint: Some("다음 메일 환경설정의 IMAP/POP3 설정에서 IMAP 사용을 켜 주세요."),
    },
    Preset {
        id: "gmail",
        name: "Gmail",
        host: "imap.gmail.com",
        port: 993,
        tls: Tls::Public,
        domains: &["gmail.com", "googlemail.com"],
        password_label: APP_PASSWORD,
        guide: "Google 계정의 보안 설정에서 2단계 인증을 켜고 앱 비밀번호를 만들어 주세요. 비밀번호 칸에는 그 16자리 앱 비밀번호를 넣습니다.",
        webmail: "https://mail.google.com/",
        hint: "Google 계정에서 만든 앱 비밀번호인지 확인해 주세요.",
        imap_hint: Some("Gmail 설정의 전달 및 POP/IMAP에서 IMAP 사용을 켜 주세요."),
    },
    Preset {
        id: "sogang",
        name: "서강대학교 메일",
        host: "mail.sogang.ac.kr",
        port: 293,
        tls: Tls::Sogang,
        domains: &["sogang.ac.kr"],
        password_label: "비밀번호",
        guide: "서강대학교 메일 계정의 비밀번호를 그대로 넣어 주세요.",
        webmail: "https://mail.sogang.ac.kr/",
        hint: "학교 메일 비밀번호를 확인해 주세요.",
        imap_hint: None,
    },
];

/// The preset with this id.
pub fn find(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|preset| preset.id == id)
}

/// The preset by id, or the Korean refusal for an unknown one.
pub fn require(id: &str) -> Result<&'static Preset, String> {
    find(id).ok_or_else(|| "지원하지 않는 메일 서비스입니다.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The only mail hosts Rhythm may contact. Changing this list changes
    /// the network policy: `AGENTS.md` and `docs/ARCHITECTURE.md` move with it.
    #[test]
    fn the_presets_are_the_mail_network_policy() {
        let endpoints: Vec<_> = PRESETS
            .iter()
            .map(|preset| (preset.id, preset.host, preset.port, preset.tls))
            .collect();
        assert_eq!(
            endpoints,
            [
                ("naver", "imap.naver.com", 993, Tls::Public),
                ("daum", "imap.daum.net", 993, Tls::Public),
                ("gmail", "imap.gmail.com", 993, Tls::Public),
                ("sogang", "mail.sogang.ac.kr", 293, Tls::Sogang),
            ]
        );
        assert_eq!(find("sogang").unwrap().name, "서강대학교 메일");
        assert!(find("outlook").is_none());
        assert!(require("custom").is_err());
    }

    #[test]
    fn the_webmail_links_are_fixed_https_pages_of_each_service() {
        let webmail: Vec<_> = PRESETS
            .iter()
            .map(|preset| (preset.id, preset.webmail))
            .collect();
        assert_eq!(
            webmail,
            [
                ("naver", "https://mail.naver.com/"),
                ("daum", "https://mail.daum.net/"),
                ("gmail", "https://mail.google.com/"),
                ("sogang", "https://mail.sogang.ac.kr/"),
            ]
        );
        for preset in PRESETS {
            let link = url::Url::parse(preset.webmail).unwrap();
            assert_eq!(link.scheme(), "https", "{}", preset.id);
            assert!(link.username().is_empty(), "{}", preset.id);
            assert!(link.password().is_none(), "{}", preset.id);
            assert_eq!(link.path(), "/", "{}", preset.id);
        }
    }

    #[test]
    fn the_add_form_sees_no_host_or_port() {
        let json = serde_json::to_value(find("gmail").unwrap()).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "id": "gmail",
                "name": "Gmail",
                "domains": ["gmail.com", "googlemail.com"],
                "password_label": "앱 비밀번호",
                "guide": "Google 계정의 보안 설정에서 2단계 인증을 켜고 앱 비밀번호를 만들어 주세요. 비밀번호 칸에는 그 16자리 앱 비밀번호를 넣습니다."
            })
        );
    }
}
