part of 'chat.dart';

extension _ChatAgents on _ChatPageState {
  void showBotChatCompactNotice() {
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text(context.tr('这个聊天不会重置：Bot Chat 是一段连续的对话，已改为压缩上下文')),
      ),
    );
  }

  /// `/new` picked from the command menu in a Bot Chat: send `/compress`.
  Future<void> compactBotChat() async {
    const original = '/compress';
    final command = await prepareSlash(original);
    if (!mounted || (command != null && command.prompt == null)) return;
    await submitMessage(
      original: original,
      caption: command?.prompt ?? original,
      commandDisplay: command?.display,
    );
  }
}
