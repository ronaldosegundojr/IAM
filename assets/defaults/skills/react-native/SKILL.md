---
name: react-native
description: Apps mobile com React Native e Expo (navegação, componentes nativos, permissões, build EAS). Use com projetos Expo/React Native, app.json, telas mobile ou erros do Metro.
---

# React Native / Expo

- Novo app: `npx create-expo-app@latest nome` (template com Expo Router). Rodar: `npx expo start` (use background=true).
- Navegação: Expo Router (pastas em `app/`). Estilo: `StyleSheet.create` ou NativeWind se o projeto usar.
- APIs nativas via pacotes Expo (`npx expo install expo-camera expo-location ...`) — `expo install` escolhe versões compatíveis com o SDK.
- Permissões: peça em tempo de uso e trate negação. Configure textos em `app.json` (ios.infoPlist / android.permissions).
- Listas grandes: `FlatList`; imagens: `expo-image`. Teste em tamanhos de tela diferentes e no modo escuro.
- Build: `npx eas build -p android --profile preview` (precisa de conta Expo). Checagem: `npx expo-doctor`, `npx tsc --noEmit`.
