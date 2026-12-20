//! Chiffrement de bout en bout DAVE (obligatoire sur Discord depuis mars 2026).
//!
//! S'appuie sur la crate `davey` (implémentation Rust du protocole, MIT), et
//! gère ici la partie « orchestration » : opcodes 21 à 31 du gateway vocal,
//! transitions, et récupération en cas de commit/welcome invalide.

use std::collections::HashSet;
use std::num::NonZeroU16;

use davey::{DaveSession, ProposalsOperationType};
use tracing::{debug, warn};

/// Ce que la connexion doit envoyer au gateway vocal suite à un message DAVE.
#[derive(Debug, PartialEq, Eq)]
pub enum DaveOutput {
    /// Opcode JSON (23 = transition ready, 31 = invalid commit/welcome) avec `transition_id`.
    Json { op: u8, transition_id: u16 },
    /// Opcode binaire (26 = key package, 28 = commit/welcome).
    Binary { op: u8, payload: Vec<u8> },
}

pub const OP_PREPARE_TRANSITION: u8 = 21;
pub const OP_EXECUTE_TRANSITION: u8 = 22;
pub const OP_TRANSITION_READY: u8 = 23;
pub const OP_PREPARE_EPOCH: u8 = 24;
pub const OP_EXTERNAL_SENDER: u8 = 25;
pub const OP_KEY_PACKAGE: u8 = 26;
pub const OP_PROPOSALS: u8 = 27;
pub const OP_COMMIT_WELCOME: u8 = 28;
pub const OP_ANNOUNCE_COMMIT: u8 = 29;
pub const OP_WELCOME: u8 = 30;
pub const OP_INVALID_COMMIT_WELCOME: u8 = 31;

/// Version max du protocole DAVE supportée.
pub fn max_protocol_version() -> u16 {
    davey::DAVE_PROTOCOL_VERSION
}

pub struct Dave {
    user_id: u64,
    channel_id: u64,
    version: u16,
    session: Option<DaveSession>,
    reinitializing: bool,
    pending_version: Option<(u16, u16)>,
}

impl Dave {
    pub fn new(version: u16, user_id: u64, channel_id: u64) -> Self {
        Self {
            user_id,
            channel_id,
            version,
            session: None,
            reinitializing: false,
            pending_version: None,
        }
    }

    /// (Ré)initialise la session et renvoie le key package à envoyer (op 26).
    pub fn reinit(&mut self) -> Vec<DaveOutput> {
        let Some(v) = NonZeroU16::new(self.version) else {
            if let Some(s) = self.session.as_mut() {
                let _ = s.reset();
                s.set_passthrough_mode(true, Some(10));
            }
            return Vec::new();
        };
        let res = match self.session.as_mut() {
            Some(s) => s
                .reinit(v, self.user_id, self.channel_id, None)
                .map_err(|e| e.to_string()),
            None => DaveSession::new(v, self.user_id, self.channel_id, None)
                .map(|s| self.session = Some(s))
                .map_err(|e| e.to_string()),
        };
        if let Err(e) = res {
            warn!(error = %e, "initialisation DAVE impossible");
            return Vec::new();
        }
        match self.session.as_mut().map(DaveSession::create_key_package) {
            Some(Ok(kp)) => vec![DaveOutput::Binary {
                op: OP_KEY_PACKAGE,
                payload: kp,
            }],
            Some(Err(e)) => {
                warn!(error = %e, "création du key package DAVE impossible");
                Vec::new()
            }
            None => Vec::new(),
        }
    }

    /// Opcodes JSON 21, 22, 24.
    pub fn handle_json(&mut self, op: u8, d: &serde_json::Value) -> Vec<DaveOutput> {
        let transition_id = d.get("transition_id").and_then(|v| v.as_u64()).unwrap_or(0) as u16;
        let version = d
            .get("protocol_version")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u16;
        match op {
            OP_PREPARE_TRANSITION => {
                debug!(transition_id, version, "DAVE : préparation de transition");
                if let Some(s) = self.session.as_mut() {
                    if version == 0 {
                        s.set_passthrough_mode(true, Some(24));
                    }
                    if let Err(e) = s.prepare_transition(transition_id, version) {
                        warn!(error = %e, "DAVE prepare_transition");
                    }
                }
                if transition_id == 0 {
                    self.version = version;
                    Vec::new()
                } else {
                    self.pending_version = Some((transition_id, version));
                    vec![DaveOutput::Json {
                        op: OP_TRANSITION_READY,
                        transition_id,
                    }]
                }
            }
            OP_EXECUTE_TRANSITION => {
                debug!(transition_id, "DAVE : exécution de transition");
                if let Some((id, v)) = self.pending_version.take() {
                    if id == transition_id {
                        if self.version == 0 && v > 0 {
                            if let Some(s) = self.session.as_mut() {
                                s.set_passthrough_mode(true, Some(10));
                            }
                        }
                        self.version = v;
                    }
                }
                if let Some(s) = self.session.as_mut() {
                    if let Err(e) = s.execute_transition(transition_id) {
                        warn!(error = %e, "DAVE execute_transition");
                    }
                }
                self.reinitializing = false;
                Vec::new()
            }
            OP_PREPARE_EPOCH => {
                let epoch = d.get("epoch").and_then(|v| v.as_u64()).unwrap_or(0);
                debug!(epoch, version, "DAVE : préparation d'epoch");
                if epoch == 1 {
                    self.version = version;
                    self.reinit()
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        }
    }

    /// Opcodes binaires 25, 27, 29, 30.
    pub fn handle_binary(
        &mut self,
        op: u8,
        payload: &[u8],
        connected: &HashSet<u64>,
    ) -> Vec<DaveOutput> {
        let Some(session) = self.session.as_mut() else {
            return Vec::new();
        };
        match op {
            OP_EXTERNAL_SENDER => {
                if let Err(e) = session.set_external_sender(payload) {
                    warn!(error = %e, "DAVE external sender");
                }
                Vec::new()
            }
            OP_PROPOSALS => {
                let Some((&optype, proposals)) = payload.split_first() else {
                    return Vec::new();
                };
                let optype = if optype == 1 {
                    ProposalsOperationType::REVOKE
                } else {
                    ProposalsOperationType::APPEND
                };
                let expected: Vec<u64> = connected.iter().copied().collect();
                match session.process_proposals(optype, proposals, Some(&expected)) {
                    Ok(Some(cw)) => {
                        let mut out = cw.commit;
                        if let Some(w) = cw.welcome {
                            out.extend_from_slice(&w);
                        }
                        vec![DaveOutput::Binary {
                            op: OP_COMMIT_WELCOME,
                            payload: out,
                        }]
                    }
                    Ok(None) => Vec::new(),
                    Err(e) => {
                        warn!(error = %e, "DAVE proposals");
                        Vec::new()
                    }
                }
            }
            OP_ANNOUNCE_COMMIT | OP_WELCOME => {
                if payload.len() < 2 {
                    return Vec::new();
                }
                let transition_id = u16::from_be_bytes([payload[0], payload[1]]);
                let body = &payload[2..];
                let version = self.version.max(1);
                let res = if op == OP_ANNOUNCE_COMMIT {
                    session
                        .process_commit(body)
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                } else {
                    session
                        .process_welcome(body, None)
                        .map_err(|e| e.to_string())
                };
                let res = res.and_then(|()| {
                    session
                        .prepare_transition(transition_id, version)
                        .map_err(|e| e.to_string())
                });
                match res {
                    Ok(()) if transition_id == 0 => {
                        self.reinitializing = false;
                        Vec::new()
                    }
                    Ok(()) => {
                        self.pending_version = Some((transition_id, version));
                        vec![DaveOutput::Json {
                            op: OP_TRANSITION_READY,
                            transition_id,
                        }]
                    }
                    Err(e) => {
                        warn!(error = %e, transition_id, "DAVE commit/welcome invalide, réinitialisation");
                        self.recover(transition_id)
                    }
                }
            }
            _ => Vec::new(),
        }
    }

    fn recover(&mut self, transition_id: u16) -> Vec<DaveOutput> {
        if self.reinitializing {
            return Vec::new();
        }
        self.reinitializing = true;
        let mut out = vec![DaveOutput::Json {
            op: OP_INVALID_COMMIT_WELCOME,
            transition_id,
        }];
        out.extend(self.reinit());
        out
    }

    /// Chiffre une trame Opus. Renvoie la trame telle quelle si DAVE n'est pas
    /// actif ou pas encore prêt (comme discord.js).
    pub fn encrypt<'a>(&mut self, opus: &'a [u8]) -> std::borrow::Cow<'a, [u8]> {
        if self.version == 0 {
            return std::borrow::Cow::Borrowed(opus);
        }
        match self.session.as_mut() {
            Some(s) if s.is_ready() => match s.encrypt_opus(opus) {
                Ok(c) => c,
                Err(e) => {
                    debug!(error = %e, "chiffrement DAVE impossible, trame envoyée en clair");
                    std::borrow::Cow::Borrowed(opus)
                }
            },
            _ => std::borrow::Cow::Borrowed(opus),
        }
    }

    /// Code de confidentialité affichable (identique pour tous les participants).
    pub fn privacy_code(&self) -> Option<String> {
        self.session
            .as_ref()?
            .voice_privacy_code()
            .map(str::to_owned)
            .filter(|c| !c.is_empty())
    }
}

#[cfg(test)]
mod tests {
    //! Simule le rôle du serveur vocal (external sender MLS) pour dérouler tout
    //! le protocole DAVE entre deux participants : key packages, proposition,
    //! commit/welcome, transition, puis chiffrement/déchiffrement d'une trame Opus.
    use super::*;
    use openmls::prelude::{tls_codec::Serialize, *};
    use openmls_basic_credential::SignatureKeyPair;
    use openmls_rust_crypto::OpenMlsRustCrypto;

    const CHANNEL: u64 = 1234567890;
    const BOT: u64 = 1111111111111111;
    const USER: u64 = 2222222222222222;

    struct FakeGateway {
        provider: OpenMlsRustCrypto,
        signer: SignatureKeyPair,
        sender: ExternalSender,
    }

    impl FakeGateway {
        fn new() -> Self {
            let cs = Ciphersuite::MLS_128_DHKEMP256_AES128GCM_SHA256_P256;
            let signer = SignatureKeyPair::new(cs.signature_algorithm()).unwrap();
            let sender = ExternalSender::new(
                signer.public().into(),
                BasicCredential::new(vec![0, 1, 1, 0]).into(),
            );
            Self {
                provider: OpenMlsRustCrypto::default(),
                signer,
                sender,
            }
        }

        fn external_sender(&self) -> Vec<u8> {
            self.sender.tls_serialize_detached().unwrap()
        }

        /// Payload de l'opcode 27 : [optype][proposals].
        fn propose_add(&self, key_package: &[u8]) -> Vec<u8> {
            let kp = KeyPackageIn::tls_deserialize_exact_bytes(key_package)
                .unwrap()
                .validate(self.provider.crypto(), ProtocolVersion::Mls10)
                .unwrap();
            let msg = ExternalProposal::new_add::<OpenMlsRustCrypto>(
                kp,
                GroupId::from_slice(&CHANNEL.to_be_bytes()),
                GroupEpoch::from(0),
                &self.signer,
                SenderExtensionIndex::new(0),
            )
            .unwrap();
            let mut out = vec![0u8];
            out.extend(
                VLBytes::new(msg.tls_serialize_detached().unwrap())
                    .tls_serialize_detached()
                    .unwrap(),
            );
            out
        }
    }

    fn key_package(out: Vec<DaveOutput>) -> Vec<u8> {
        match out.as_slice() {
            [DaveOutput::Binary {
                op: OP_KEY_PACKAGE,
                payload,
            }] => payload.clone(),
            o => panic!("key package attendu, reçu {o:?}"),
        }
    }

    #[test]
    fn full_dave_handshake_and_e2ee_frame() {
        let gw = FakeGateway::new();
        let mut bot = Dave::new(1, BOT, CHANNEL);
        let mut user = Dave::new(1, USER, CHANNEL);
        let _bot_kp = key_package(bot.reinit());
        let user_kp = key_package(user.reinit());

        // Avant l'établissement du groupe, les trames partent en clair.
        assert_eq!(&*bot.encrypt(b"opus"), b"opus");

        let none = HashSet::new();
        assert!(bot
            .handle_binary(OP_EXTERNAL_SENDER, &gw.external_sender(), &none)
            .is_empty());
        assert!(user
            .handle_binary(OP_EXTERNAL_SENDER, &gw.external_sender(), &none)
            .is_empty());

        // Le serveur propose d'ajouter l'utilisateur ; le bot répond par un commit + welcome (op 28).
        let connected: HashSet<u64> = [USER].into();
        let out = bot.handle_binary(OP_PROPOSALS, &gw.propose_add(&user_kp), &connected);
        let [DaveOutput::Binary {
            op: OP_COMMIT_WELCOME,
            payload: _,
        }] = out.as_slice()
        else {
            panic!("commit attendu : {out:?}")
        };
        // Discord relaie ensuite le commit et le welcome séparément. Pour les obtenir
        // séparés, on rejoue la même séquence avec un accès direct à la session.
        let gw = FakeGateway::new();
        let mut bot = Dave::new(1, BOT, CHANNEL);
        let mut user = Dave::new(1, USER, CHANNEL);
        bot.reinit();
        let user_kp = key_package(user.reinit());
        bot.handle_binary(OP_EXTERNAL_SENDER, &gw.external_sender(), &none);
        user.handle_binary(OP_EXTERNAL_SENDER, &gw.external_sender(), &none);
        let proposals = gw.propose_add(&user_kp);
        let cw = bot
            .session
            .as_mut()
            .unwrap()
            .process_proposals(
                ProposalsOperationType::APPEND,
                &proposals[1..],
                Some(&[USER]),
            )
            .unwrap()
            .unwrap();
        let welcome = cw.welcome.expect("welcome pour le nouvel arrivant");

        // Annonce du commit (op 29) au bot et welcome (op 30) à l'utilisateur, transition 7.
        let mut commit_msg = 7u16.to_be_bytes().to_vec();
        commit_msg.extend(&cw.commit);
        assert_eq!(
            bot.handle_binary(OP_ANNOUNCE_COMMIT, &commit_msg, &connected),
            vec![DaveOutput::Json {
                op: OP_TRANSITION_READY,
                transition_id: 7
            }]
        );
        let mut welcome_msg = 7u16.to_be_bytes().to_vec();
        welcome_msg.extend(&welcome);
        assert_eq!(
            user.handle_binary(OP_WELCOME, &welcome_msg, &[BOT].into()),
            vec![DaveOutput::Json {
                op: OP_TRANSITION_READY,
                transition_id: 7
            }]
        );

        // Exécution de la transition (op 22).
        let exec = serde_json::json!({ "transition_id": 7 });
        assert!(bot.handle_json(OP_EXECUTE_TRANSITION, &exec).is_empty());
        assert!(user.handle_json(OP_EXECUTE_TRANSITION, &exec).is_empty());

        // Même code de confidentialité des deux côtés.
        assert!(bot.privacy_code().is_some());
        assert_eq!(bot.privacy_code(), user.privacy_code());

        // Une trame Opus chiffrée par le bot est déchiffrable par l'autre participant.
        let opus: Vec<u8> = (0..120u8).collect();
        let frame = bot.encrypt(&opus).into_owned();
        assert_ne!(frame, opus, "la trame doit être chiffrée");
        assert_eq!(&frame[frame.len() - 2..], &[0xFA, 0xFA], "marqueur DAVE");
        let clear = user
            .session
            .as_mut()
            .unwrap()
            .decrypt(BOT, davey::MediaType::AUDIO, &frame)
            .unwrap();
        assert_eq!(clear, opus);
    }

    #[test]
    fn invalid_commit_triggers_recovery() {
        let gw = FakeGateway::new();
        let mut bot = Dave::new(1, BOT, CHANNEL);
        bot.reinit();
        bot.handle_binary(OP_EXTERNAL_SENDER, &gw.external_sender(), &HashSet::new());
        let mut garbage = 3u16.to_be_bytes().to_vec();
        garbage.extend([1, 2, 3, 4]);
        let out = bot.handle_binary(OP_WELCOME, &garbage, &HashSet::new());
        assert_eq!(
            out[0],
            DaveOutput::Json {
                op: OP_INVALID_COMMIT_WELCOME,
                transition_id: 3
            }
        );
        assert!(
            matches!(
                out[1],
                DaveOutput::Binary {
                    op: OP_KEY_PACKAGE,
                    ..
                }
            ),
            "nouveau key package"
        );
    }
}
