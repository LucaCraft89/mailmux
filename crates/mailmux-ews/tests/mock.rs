//! What the real test server cannot show: an old server, and flags with a
//! third state.

use mailmux_core::{Flags, MailProvider, RemoteAction};
use mailmux_ews::{EwsAuth, EwsConfig, EwsProvider};
use wiremock::matchers::{body_string_contains, header, method};
use wiremock::{Mock, MockServer, ResponseTemplate};

const NS: &str = "xmlns:m=\"urn:m\" xmlns:t=\"urn:t\"";

fn answer(name: &str, parts: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_string(format!(
        "<s:Envelope xmlns:s=\"urn:s\" {NS}><s:Body><m:{name}Response><m:ResponseMessages>{parts}</m:ResponseMessages></m:{name}Response></s:Body></s:Envelope>"
    ))
}

#[tokio::test]
async fn an_old_server_and_completed_messages() {
    let s = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string_contains("Exchange2013_SP1"))
        .respond_with(ResponseTemplate::new(500).set_body_string(
            "<s:Envelope xmlns:s=\"urn:s\"><s:Body><s:Fault><faultcode>a</faultcode><faultstring>old</faultstring><detail>\
             <e:ResponseCode xmlns:e=\"urn:e\">ErrorInvalidServerVersion</e:ResponseCode></detail></s:Fault></s:Body></s:Envelope>",
        ))
        .with_priority(2)
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(header("authorization", "Basic YUB4LmV4YW1wbGU6cHc="))
        .and(body_string_contains("<m:GetItem>"))
        .and(body_string_contains("Exchange2010_SP1"))
        .respond_with({
            let item = |id: &str, flag: u8| {
                format!(
                    "<m:GetItemResponseMessage ResponseClass=\"Success\"><m:Items><t:Message><t:ItemId Id=\"{id}\"/><t:ExtendedProperty>\
                     <t:ExtendedFieldURI PropertyTag=\"0x1090\" PropertyType=\"Integer\"/><t:Value>{flag}</t:Value></t:ExtendedProperty></t:Message></m:Items></m:GetItemResponseMessage>"
                )
            };
            answer("GetItem", &(item("completed", 1) + &item("flagged", 2)))
        })
        .with_priority(3)
        .mount(&s)
        .await;
    Mock::given(body_string_contains("<m:UpdateItem"))
        .and(body_string_contains("Exchange2010_SP1"))
        .respond_with(answer("UpdateItem", "<m:UpdateItemResponseMessage ResponseClass=\"Success\"/><m:UpdateItemResponseMessage ResponseClass=\"Error\"><m:ResponseCode>ErrorItemNotFound</m:ResponseCode></m:UpdateItemResponseMessage>"))
        .with_priority(3)
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(body_string_contains("<soap:Envelope"))
        .respond_with(ResponseTemplate::new(400))
        .with_priority(9)
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401).insert_header("www-authenticate", "Basic realm=\"x\""))
        .with_priority(10)
        .mount(&s)
        .await;

    let auth = EwsAuth::Password { password: "pw".into() };
    let p = EwsProvider::new(EwsConfig { url: s.uri(), email: "a@x.example".into(), username: String::new(), auth }).unwrap();
    let read = |id: &str| RemoteAction::SetFlags { remote_id: format!("f\u{1F}{id}"), flags: Flags { seen: true, ..Default::default() } };
    p.apply_batch(&[read("completed"), read("flagged")]).await.unwrap();

    let last = s.received_requests().await.unwrap().pop().unwrap();
    let body = String::from_utf8(last.body).unwrap();
    assert!(!body.contains("SuppressReadReceipts"), "unknown to Exchange 2010");
    let (completed, flagged) = body.split_once("Id=\"flagged\"").unwrap();
    assert!(!completed.contains("0x1090") && flagged.contains("0x1090"), "completed stays");
    assert!(p.apply(&RemoteAction::Destroy { remote_id: "elsewhere".into() }).await.is_err());
}
