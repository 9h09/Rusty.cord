# Changelog

## 0.1.0

- Gateway : sharding automatique, heartbeat, RESUME, détection des connexions zombies, zlib-stream.
- REST : rate limits par bucket + global, retries, pièces jointes, erreurs typées.
- Interactions : commandes slash et contextuelles, boutons, menus, modals, autocomplétion, collecteurs.
- Builders façon discord.js, cache opt-in avec anciennes valeurs.
- Feature `voice` : gateway vocal v8, UDP, AES-256-GCM / XChaCha20-Poly1305, chiffrement de bout en bout DAVE,
  lecteur de musique (ffmpeg + yt-dlp) avec file, pause, seek, volume, boucle, mélange, déconnexion automatique.
