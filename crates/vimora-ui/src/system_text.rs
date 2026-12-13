//! Compatibility translations for machine-generated results, never chat/user content.
//! Braced slots match complete system templates; captured paths, names and errors stay intact.
type Row = (&'static str, &'static str, &'static str);
const ROWS: &[Row] = &[
    ("VIMORA o'chirilmoqda", "Student program removal in progress", "Удаление ученической программы"),
    ("VIMORA yangilanmoqda", "Student program update in progress", "Обновление ученической программы"),
    ("VIMORA yangilanmoqda (2-usul)", "Updating student program (fallback)", "Обновление ученической программы (резервный способ)"),
    ("VIMORA yangilanishi tekshirilmoqda", "Checking student program updates", "Проверка обновлений ученической программы"),
    ("Yangilanishlar tekshirilmoqda", "Checking for updates", "Проверка обновлений"),
    ("Yangilanishlar o'rnatilmoqda", "Installing updates", "Установка обновлений"),
    ("Dasturlar ro'yxati olinmoqda", "Reading application list", "Получение списка программ"),
    ("Dasturlar yangilanmoqda", "Updating applications", "Обновление программ"),
    ("Dastur o'chirilmoqda", "Removing application", "Удаление программы"),
    ("VIMORA {0} yuklanmoqda (2-usul) {1}%", "Downloading student program {0} (fallback) {1}%", "Загрузка ученической программы {0} (резервный способ) {1}%"),
    ("VIMORA {0} yuklanmoqda {1}%", "Downloading student program {0} {1}%", "Загрузка ученической программы {0} {1}%"),
    ("VIMORA {0} o'rnatilmoqda (2-usul)", "Installing student program {0} (fallback)", "Установка ученической программы {0} (резервный способ)"),
    ("VIMORA {0} o'rnatilmoqda · {1}", "Installing student program {0} · {1}", "Установка ученической программы {0} · {1}"),
    ("VIMORA {0} o'rnatilmoqda", "Installing student program {0}", "Установка ученической программы {0}"),
    ("VIMORA {0} o'rnatildi — qayta ishga tushmoqda", "Student program {0} installed; restarting", "Ученическая программа {0} установлена; перезапуск"),
    ("VIMORA {0} o'rnatildi", "Student program {0} installed", "Ученическая программа {0} установлена"),
    ("VIMORA {0} — eng so'nggi versiya", "Student program {0} is up to date", "Установлена последняя версия ученической программы: {0}"),
    ("VIMORA yangilanmadi: {0}", "Student program update failed: {0}", "Не удалось обновить ученическую программу: {0}"),
    ("VIMORA {0} o'rnatilmadi ({1}, {2}-urinish) — keyinroq yana urinib ko'riladi", "Student program {0} installation failed ({1}, attempt {2}); will retry later", "Установка ученической программы {0} не удалась ({1}, попытка {2}); повторим позже"),
    ("Dasturlar yangilanmoqda: {0} ({1}/{2}) {3}%", "Updating applications: {0} ({1}/{2}) {3}%", "Обновление программ: {0} ({1}/{2}) {3}%"),
    ("Dastur yangilanishlari: {0} ta o'zgardi ({1} ta o'chirildi)", "Application updates: {0} changed ({1} disabled)", "Обновления программ: изменено {0}, отключено {1}"),
    ("hozir boshqa jarayon ketmoqda: {0}", "Another operation is running: {0}", "Уже выполняется другая операция: {0}"),
    ("{0} (allaqachon boshlangan)", "{0} (already started)", "{0} (уже запущено)"),
    ("{0} — qayta yuklanmoqda", "{0}; restarting computer", "{0}; перезагрузка компьютера"),
    ("fayllar almashtirilmoqda", "replacing files", "замена файлов"),
    ("sozlanmoqda", "configuring", "настройка"),
    ("tugatilmoqda", "finishing", "завершение"),
    ("dastur papkasi yo'q", "Program directory missing", "Папка программы не найдена"),
    ("yangi fayl nusxalanmadi", "Could not copy new file", "Не удалось скопировать новый файл"),
    ("yuklangan fayl noto'g'ri", "Invalid downloaded file", "Загруженный файл повреждён"),
    ("eski faylni chetga surib bo'lmadi", "Could not move previous file", "Не удалось переместить предыдущий файл"),
    ("yangi faylni joyiga qo'yib bo'lmadi: {0}", "Could not replace program file: {0}", "Не удалось заменить файл программы: {0}"),
    ("fayl nomi yo'q", "File name missing", "Не указано имя файла"),
    ("yangilanish faylini o'qib bo'lmadi", "Could not read update file", "Не удалось прочитать файл обновления"),
    ("bu fayl faqat Windows uchun", "This file is for Windows only", "Этот файл предназначен только для Windows"),
    ("Muzlatish yoqilgan: VIMORA {0} ni o'rnatish uchun avval uni o'chiring", "Disk protection is active; disable it before installing student program {0}", "Защита диска включена; отключите её перед установкой ученической программы {0}"),
    ("VIMORA allaqachon yangilanmoqda", "Student program update already running", "Обновление ученической программы уже выполняется"),
    ("bu tizimda overlay tarkibini ko'rib bo'lmaydi (Windows UWF) — yo'lni qo'lda kiriting", "Cannot list protected changes on this system (Windows UWF); enter the path manually", "Просмотр изменений на этой системе недоступен (Windows UWF); укажите путь вручную"),
    ("{0} ta o'zgarish topildi", "Changes found: {0}", "Найдено изменений: {0}"),
    ("noto'g'ri nom: 1–15 ta harf, raqam yoki '-'", "Invalid name: use 1–15 letters, digits or '-'", "Недопустимое имя: используйте 1–15 букв, цифр или '-'"),
    ("UAC faqat Windowsda bor", "UAC is only available on Windows", "UAC доступен только в Windows"),
    ("seansdan chiqarish foydalanuvchi agentida bajariladi", "Sign out must run in the student user session", "Выход должен выполняться в сеансе пользователя ученической программы"),
    ("seansdan chiqarilmoqda", "Signing out", "Выход из сеанса"),
    ("Kompyuter o'qituvchidan ajratildi", "Computer unpaired from teacher", "Привязка компьютера к учителю снята"),
    ("o'qituvchidan ajratildi", "Unpaired from teacher", "Привязка к учителю снята"),
    ("kompyuter hali o'qituvchiga bog'lanmagan", "Computer is not paired with a teacher", "Компьютер не привязан к учителю"),
    ("imzo noto'g'ri — buyruq rad etildi", "Invalid signature; command rejected", "Неверная подпись; команда отклонена"),
    ("o'qituvchi bilan bog'lanmagan", "Not paired with teacher", "Нет привязки к учителю"),
    ("o'qituvchi sessiyasi yo'q", "Teacher session missing", "Сеанс учителя не найден"),
    ("VIMORA xizmati noto'g'ri javob berdi", "Unexpected student service response", "Неожиданный ответ службы ученической программы"),
    ("VIMORA xizmatiga ulanib bo'lmadi: {0} — bu kompyuterda bajarilganda: {1}", "Student service unavailable: {0}; local execution failed: {1}", "Служба ученической программы недоступна: {0}; ошибка локального выполнения: {1}"),
    ("Doimiy qulf uchun yangilangan VIMORA xizmati kerak: {0}", "Updated student service required for persistent locking: {0}", "Для постоянной блокировки нужна обновлённая служба ученической программы: {0}"),
    ("noto'g'ri buyruq: {0}", "Invalid command: {0}", "Неверная команда: {0}"),
    ("fayl nomi noto'g'ri", "Invalid file name", "Недопустимое имя файла"),
    ("dastur noto'g'ri", "Invalid application", "Недопустимая программа"),
    ("o'chirilmadi: {0}", "Removal failed: {0}", "Удаление не удалось: {0}"),
    ("{0} o'chirildi", "Removed: {0}", "Удалено: {0}"),
    ("winget ro'yxat bermadi: {0}", "winget did not return an application list: {0}", "winget не вернул список программ: {0}"),
    ("{0} ta dastur yangilandi, {1} tasi o'rnatilmadi ({2})", "Applications updated: {0}; failed: {1} ({2})", "Обновлено программ: {0}; ошибок: {1} ({2})"),
    ("o'rnatuvchi xatosi ({0})", "Installer error ({0})", "Ошибка установщика ({0})"),
    ("jarayon topilmadi (PID {0})", "Process not found (PID {0})", "Процесс не найден (PID {0})"),
    ("{0} (PID {1}) ni yopib bo'lmadi: huquq yetmaydi", "Cannot close {0} (PID {1}): insufficient permissions", "Не удалось закрыть {0} (PID {1}): недостаточно прав"),
    ("noto'g'ri xizmat nomi", "Invalid service name", "Недопустимое имя службы"),
    ("(bajarildi, natija bo'sh)", "(completed, empty output)", "(выполнено, результат пуст)"),
    ("to'xtatildi", "stopped", "остановлено"),
    ("brauzer ishga tushirildi, lekin oyna paydo bo'lmadi (brauzer o'rnatilmagan yoki bloklangan bo'lishi mumkin)", "Browser started but no window appeared; it may be missing or blocked", "Браузер запущен, но окно не появилось; возможно, он не установлен или заблокирован"),
    ("brauzerni ochib bo'lmadi: {0}", "Could not open browser: {0}", "Не удалось открыть браузер: {0}"),
    ("fayl topilmadi: {0}", "File not found: {0}", "Файл не найден: {0}"),
    ("{0} topilmadi", "Not found: {0}", "Не найдено: {0}"),
    ("{0}: oyna ochilmadi", "{0}: window could not open", "{0}: не удалось открыть окно"),
    ("Bu kompyuterda oynalarni chizib bo'lmadi (grafik drayver?) — qulf ekrani va xabarlar ishlamasligi mumkin", "Windows could not be rendered; lock screen and messages may not work (check graphics driver)", "Не удалось отрисовать окна; экран блокировки и сообщения могут не работать (проверьте видеодрайвер)"),
    ("taqiqlangan so'z \"{0}\" — {1}", "Blocked keyword \"{0}\" — {1}", "Запрещённое слово «{0}» — {1}"),
    ("Kompyuter ko'k ekran (BSOD) bilan qayta yuklangan ({0}): {1}", "Computer restarted after a blue screen (BSOD) ({0}): {1}", "Компьютер перезагрузился после синего экрана (BSOD) ({0}): {1}"),
    ("Shadow rejim yoqilmagan — vazifani to'g'ridan-to'g'ri bajaring", "Disk protection is not enabled; run the task directly", "Защита диска не включена; выполните задачу напрямую"),
    ("Shadow hozir ishlamayapti — o'zgarishlar allaqachon doim saqlanmoqda", "Disk protection is inactive; changes are already permanent", "Защита диска неактивна; изменения уже сохраняются постоянно"),
    ("commit bajarilmadi — {0}", "Commit failed: {0}", "Сохранение изменений не удалось: {0}"),
    ("Commit: {0} ta o'zgarish Shadow ichiga qo'shildi", "Commit: {0} changes saved through disk protection", "Сохранено изменений через защиту диска: {0}"),
    ("Commit: {0} ta saqlandi, {1} ta xato — {2}", "Commit: {0} saved, {1} errors — {2}", "Сохранено: {0}, ошибок: {1} — {2}"),
    ("Commit sikli tugadi — Shadow qayta yoqilmoqda", "Commit cycle complete; re-enabling disk protection", "Цикл сохранения завершён; включение защиты диска"),
    ("qayta yuklab bo'lmadi: {0}", "Could not restart computer: {0}", "Не удалось перезагрузить компьютер: {0}"),
    ("Shadow ni qayta yoqib bo'lmadi: {0}", "Could not re-enable disk protection: {0}", "Не удалось включить защиту диска: {0}"),
    ("Muzlatish yoqildi: endi qayta yuklanganda barcha o'zgarishlar o'chadi", "Disk protection enabled: changes will be discarded on restart", "Защита диска включена: изменения будут удалены при перезагрузке"),
    ("Muzlatishni yoqib bo'lmadi: 3 marta qayta yuklandi, filtr ishga tushmadi", "Disk protection failed: filter inactive after 3 restarts", "Защита диска не включилась: фильтр не запустился после трёх перезагрузок"),
    ("Muzlatishni sozlab bo'lmadi: {0}", "Could not configure disk protection: {0}", "Не удалось настроить защиту диска: {0}"),
    ("Muzlatish sozlandi — kompyuter qayta yuklanmoqda", "Disk protection configured; restarting computer", "Защита диска настроена; перезагрузка компьютера"),
    ("Shadow himoyasi o'chirilgan edi — avtomatik qayta yoqildi", "Disk protection was disabled; restored automatically", "Защита диска была отключена; восстановлена автоматически"),
    ("Shadow himoyasini tiklab bo'lmadi: {0}", "Could not restore disk protection: {0}", "Не удалось восстановить защиту диска: {0}"),
    ("Doim saqlanadigan: {0} ta fayl saqlanmadi ({1})", "Persistent files: {0} files could not be saved ({1})", "Постоянные файлы: не удалось сохранить {0} файлов ({1})"),
    ("deyarli to'ldi — kompyuterni qayta yuklang", "almost full; restart the computer", "почти заполнено; перезагрузите компьютер"),
    ("to'lib bormoqda", "filling up", "заполняется"),
    ("overlayroot paketi birinchi yoqishda o'rnatiladi", "overlayroot will be installed when first enabled", "Пакет overlayroot будет установлен при первом включении"),
    ("overlayroot o'rnatilmagan", "overlayroot is not installed", "overlayroot не установлен"),
    ("Shadow rejim o'chirildi — qayta yuklash kerak", "Disk protection disabled; restart required", "Защита диска отключена; нужна перезагрузка"),
    ("papka yo'li to'liq bo'lishi kerak: {0}", "An absolute directory path is required: {0}", "Требуется полный путь к папке: {0}"),
    ("{0} ta papka doim saqlanadi", "Persistent directories: {0}", "Постоянных папок: {0}"),
    ("{0} ta fayl/papka doim saqlanadi", "Persistent files/directories: {0}", "Постоянных файлов/папок: {0}"),
    ("Shadow Defender o'rnatilmagan (CmdTool.exe topilmadi)", "Shadow Defender is not installed (CmdTool.exe missing)", "Shadow Defender не установлен (CmdTool.exe не найден)"),
    ("Shadow Defender buyrug'i bajarilmadi ({0}, kod {1}) — parol to'g'rimi? {2}", "Shadow Defender command failed ({0}, code {1}); check the password: {2}", "Команда Shadow Defender не выполнена ({0}, код {1}); проверьте пароль: {2}"),
    ("Shadow Defender o'rnatilmagan — uni shu kompyuterga o'rnating (shadowdefender.com)", "Shadow Defender is not installed; install it on this computer (shadowdefender.com)", "Shadow Defender не установлен; установите его на этом компьютере (shadowdefender.com)"),
    ("Shadow Defender javob bermadi (holat taxminiy)", "Shadow Defender did not respond (estimated state)", "Shadow Defender не ответил (состояние приблизительное)"),
    ("Shadow Defender o'chirildi — qayta yuklash kerak", "Shadow Defender disabled; restart required", "Shadow Defender отключён; нужна перезагрузка"),
    ("UWF o'rnatildi — qayta yuklash kerak", "UWF installed; restart required", "UWF установлен; нужна перезагрузка"),
    ("UWF yo'q: Windows 10/11 Education yoki Enterprise kerak (Muzlatish yoqilsa, VIMORA o'zi o'rnatadi)", "UWF missing: Windows 10/11 Education or Enterprise required (installed when disk protection is enabled)", "UWF отсутствует: нужна Windows 10/11 Education или Enterprise (устанавливается при включении защиты диска)"),
    ("UWF komponenti o'rnatildi — kompyuter qayta yuklanadi, keyin muzlatish o'zi sozlanadi", "UWF installed; computer will restart and configure disk protection", "UWF установлен; после перезагрузки защита диска настроится автоматически"),
    ("bu Windows nashrida UWF yo'q (Education yoki Enterprise kerak): {0}", "UWF unavailable in this Windows edition (Education or Enterprise required): {0}", "UWF недоступен в этой редакции Windows (нужна Education или Enterprise): {0}"),
    ("UWF o'rnatilmagan", "UWF is not installed", "UWF не установлен"),
    ("Muzlatish (UWF) o'chirildi — qayta yuklash kerak", "Disk protection (UWF) disabled; restart required", "Защита диска (UWF) отключена; нужна перезагрузка"),
    ("{0} dagi fayllarni saqlab bo'lmadi: {1}", "Could not commit files at {0}: {1}", "Не удалось сохранить файлы в {0}: {1}"),
    ("{0} ta yo'lni saqlanadiganlar ro'yxatiga qo'shib bo'lmadi ({1})", "Could not add {0} paths to persistent exclusions ({1})", "Не удалось добавить {0} путей в постоянные исключения ({1})"),
    ("Windows Update javob bermadi: {0}", "Windows Update did not respond: {0}", "Центр обновления Windows не ответил: {0}"),
    ("Windows: {0} ta yangilanish o'rnatildi", "Windows: {0} updates installed", "Windows: установлено обновлений — {0}"),
    ("NetControl o'chirildi", "NetControl disabled", "Сетевые ограничения отключены"),
    ("Saytlar: oq ro'yxat o'chirildi", "Website allowlist disabled", "Список разрешённых сайтов отключён"),
    ("Saytlar: faqat {0} ta saytga ruxsat", "Allowed websites: {0}", "Разрешено сайтов: {0}"),
    ("Devices: all allowed", "Devices: all allowed", "Устройства: всё разрешено"),
    ("Restricted devices: {0}", "Restricted devices: {0}", "Ограниченные устройства: {0}"),
    ("Network: unrestricted", "Network: unrestricted", "Сеть: без ограничений"),
    ("Network: {0}", "Network: {0}", "Сеть: {0}"),
    ("Update policy: operating system — {0}, applications — {1}", "Update policy: operating system — {0}, applications — {1}", "Политика обновлений: операционная система — {0}, программы — {1}"),
];

fn capture<'a>(pattern: &str, text: &'a str) -> Option<Vec<&'a str>> {
    let mut pattern = pattern;
    let mut text = text;
    let mut values = Vec::new();
    while let Some(open) = pattern.find('{') {
        text = text.strip_prefix(&pattern[..open])?;
        let close = pattern[open..].find('}')? + open;
        let index = pattern[open + 1..close].parse::<usize>().ok()?;
        if index != values.len() {
            return None;
        }
        pattern = &pattern[close + 1..];
        let end = if let Some(next) = pattern.find('{') {
            // Adjacent slots are ambiguous and deliberately unsupported.
            if next == 0 {
                return None;
            }
            text.find(&pattern[..next])?
        } else if pattern.is_empty() {
            text.len()
        } else {
            text.len()
                .checked_sub(pattern.len())
                .filter(|_| text.ends_with(pattern))?
        };
        values.push(&text[..end]);
        text = &text[end..];
    }
    (text == pattern).then_some(values)
}

fn render(pattern: &str, values: &[&str]) -> String {
    // Single pass: a captured filename such as "{1}.txt" must never become a placeholder.
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let close = rest[open..].find('}').expect("validated template") + open;
        let index: usize = rest[open + 1..close].parse().expect("numeric slot");
        out.push_str(values[index]);
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

pub fn localize(text: &str, russian: bool) -> String {
    // Prefer the most specific complete template over a generic prefix + trailing slot.
    let mut best = None;
    for &(legacy, en, ru) in ROWS {
        for source in [legacy, en, ru] {
            if let Some(values) = capture(source, text) {
                let specificity = source.len() - values.len() * 3;
                if best
                    .as_ref()
                    .is_none_or(|(score, _, _)| specificity > *score)
                {
                    best = Some((specificity, if russian { ru } else { en }, values));
                }
            }
        }
    }
    best.map_or_else(
        || text.to_owned(),
        |(_, target, values)| render(target, &values),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_system_template_translates_both_ways() {
        let values: Vec<_> = (0..8).map(|i| format!("VALUE_{i}")).collect();
        let refs: Vec<_> = values.iter().map(String::as_str).collect();
        for &(legacy, en, ru) in ROWS {
            for source in [legacy, en, ru] {
                let input = render(source, &refs);
                assert_eq!(localize(&input, false), render(en, &refs), "{source}");
                assert_eq!(localize(&input, true), render(ru, &refs), "{source}");
            }
        }
    }
    #[test]
    fn unknown_text_and_captured_values_are_not_rewritten() {
        for text in [
            "Hi!",
            "C:\\o'chirilmadi\\x.txt",
            "",
            "My VIMORA o'chirilmoqda message",
        ] {
            assert_eq!(localize(text, true), text);
        }
        assert_eq!(
            localize("fayl topilmadi: C:\\{1}.txt", true),
            "Файл не найден: C:\\{1}.txt"
        );
        assert!(capture("x {0}{1}", "x abc").is_none());
    }
}
