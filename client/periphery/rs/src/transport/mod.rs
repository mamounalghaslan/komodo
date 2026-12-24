use anyhow::{Context as _, anyhow};
use encoding::{
  CastBytes, Decode, Encode, EncodedChannel, EncodedJsonMessage,
  EncodedResponse, WithChannel, impl_cast_bytes_vec,
  impl_from_for_wrapper,
};

mod login;
pub use login::*;
use serde::de::DeserializeOwned;
use strum::EnumDiscriminants;
use uuid::Uuid;

// ===================
//  TRANSPORT MESSAGE
// ===================

#[derive(Debug, Clone)]
pub struct EncodedTransportMessage(Vec<u8>);

impl_cast_bytes_vec!(EncodedTransportMessage, Vec);

/// What the last byte of a 2.4 terminal message is. Not to be used
/// for another kind of message.
const TERMINAL_DATA: u8 = 3;

impl EncodedTransportMessage {
  /// Whether it is the data of a terminal, which only versions before
  /// 3.0 have. One left open while the other side was upgraded keeps
  /// sending it: it is to be ignored.
  pub fn is_terminal_data(&self) -> bool {
    self.0.last() == Some(&TERMINAL_DATA)
  }
}

/// When an EncodedTransportMessage is received,
/// it is decoded into this type.
///
/// Note that inner bytes for top level message variants are left as is,
/// as their decoding is left to specific handler.
/// The main receiving hot loop should do minimal parsing.
#[derive(Debug, EnumDiscriminants)]
#[strum_discriminants(name(TransportMessageVariant))]
pub enum TransportMessage {
  Login(EncodedLoginMessage),
  Request(EncodedRequestMessage),
  Response(EncodedResponseMessage),
}

impl Encode<EncodedTransportMessage> for TransportMessage {
  fn encode(self) -> EncodedTransportMessage {
    let variant: TransportMessageVariant = (&self).into();
    let variant_byte = variant.as_byte();
    let mut bytes = match self {
      TransportMessage::Login(data) => data.into_vec(),
      TransportMessage::Request(data) => data.0.into_vec(),
      TransportMessage::Response(data) => data.0.into_vec(),
    };
    bytes.push(variant_byte);
    EncodedTransportMessage(bytes)
  }
}

impl Decode<TransportMessage> for EncodedTransportMessage {
  fn decode(self) -> anyhow::Result<TransportMessage> {
    let mut bytes = self.0;
    let variant_byte = bytes
      .pop()
      .context("Failed to decode message | bytes are empty")?;
    use TransportMessageVariant::*;
    let message =
      match TransportMessageVariant::from_byte(variant_byte)? {
        Login => TransportMessage::Login(
          EncodedLoginMessage::from_vec(bytes),
        ),
        Request => TransportMessage::Request(EncodedRequestMessage(
          EncodedChannel::from_vec(bytes),
        )),
        Response => TransportMessage::Response(
          EncodedResponseMessage(EncodedChannel::from_vec(bytes)),
        ),
      };
    Ok(message)
  }
}

impl TransportMessageVariant {
  pub fn from_byte(byte: u8) -> anyhow::Result<Self> {
    use TransportMessageVariant::*;
    let variant = match byte {
      0 => Login,
      1 => Request,
      2 => Response,
      other => {
        return Err(anyhow!(
          "Got unrecognized TransportMessageVariant byte: {other}"
        ));
      }
    };
    Ok(variant)
  }

  pub fn as_byte(self) -> u8 {
    use TransportMessageVariant::*;
    match self {
      Login => 0,
      Request => 1,
      Response => 2,
    }
  }
}

// =================
//  REQUEST MESSAGE
// =================

#[derive(Debug)]
pub struct EncodedRequestMessage(EncodedChannel<EncodedJsonMessage>);

impl_cast_bytes_vec!(EncodedRequestMessage, EncodedChannel);

pub struct RequestMessage(WithChannel<EncodedJsonMessage>);

impl RequestMessage {
  pub fn map_decode<T: DeserializeOwned>(
    self,
  ) -> anyhow::Result<WithChannel<T>> {
    self.0.map_decode()
  }

  /// The channel and the request JSON, as is: a request which
  /// doesn't parse can still be answered on its channel.
  pub fn into_parts(self) -> (Uuid, Vec<u8>) {
    (self.0.channel, self.0.data.into_vec())
  }
}

impl RequestMessage {
  pub fn new(channel: Uuid, json: EncodedJsonMessage) -> Self {
    Self(WithChannel {
      channel,
      data: json,
    })
  }
}

impl Encode<EncodedTransportMessage> for RequestMessage {
  fn encode(self) -> EncodedTransportMessage {
    TransportMessage::Request(EncodedRequestMessage(self.0.encode()))
      .encode()
  }
}

impl Decode<RequestMessage> for EncodedRequestMessage {
  fn decode(self) -> anyhow::Result<RequestMessage> {
    self.0.decode().map(RequestMessage)
  }
}

// ==================
//  RESPONSE MESSAGE
// ==================

#[derive(Debug)]
pub struct EncodedResponseMessage(
  EncodedChannel<EncodedResponse<EncodedJsonMessage>>,
);

impl_from_for_wrapper!(
  EncodedResponseMessage,
  EncodedChannel<EncodedResponse<EncodedJsonMessage>>
);

impl_cast_bytes_vec!(EncodedResponseMessage, EncodedChannel);

pub struct ResponseMessage(
  WithChannel<EncodedResponse<EncodedJsonMessage>>,
);

impl ResponseMessage {
  pub fn new(
    channel: Uuid,
    response: EncodedResponse<EncodedJsonMessage>,
  ) -> Self {
    Self(WithChannel {
      channel,
      data: response,
    })
  }

  pub fn into_inner(
    self,
  ) -> WithChannel<EncodedResponse<EncodedJsonMessage>> {
    self.0
  }
}

impl Encode<EncodedTransportMessage> for ResponseMessage {
  fn encode(self) -> EncodedTransportMessage {
    TransportMessage::Response(EncodedResponseMessage(
      self.0.encode(),
    ))
    .encode()
  }
}

impl Decode<ResponseMessage> for EncodedResponseMessage {
  fn decode(self) -> anyhow::Result<ResponseMessage> {
    self.0.decode().map(ResponseMessage)
  }
}
