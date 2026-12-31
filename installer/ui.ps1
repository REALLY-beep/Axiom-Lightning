# Standard Windows Installer controls only. The UI never starts a custom executable.
# INSTALLDIR is a public Directory property. BROWSEPATH is a disposable choice
# so cancelling the picker cannot overwrite a path entered on the first page.
Add-MsiTable TextStyle 'TextStyle|FaceName|Size|Color|StyleBits' 's72|s32|i2|I4|I2' 'TextStyle' @(
    'Body|Segoe UI|9||0', 'Title|Segoe UI|14|2433310|1', 'Hint|Segoe UI|9|5263440|0'
)
Add-MsiTable Dialog 'Dialog|HCentering|VCentering|Width|Height|Attributes|Title|Control_First|Control_Default|Control_Cancel' 's72|i2|i2|i2|i2|I4|L128|s50|S50|S50' 'Dialog' @(
    'FolderDlg|50|50|378|200|3|Установка Axiom Lightning|Location|Install|Cancel',
    'BrowseDlg|50|50|378|260|3|Выбор папки для Axiom Lightning|Drives|Choose|Back',
    'FinishDlg|50|50|378|118|3|Axiom Lightning|Done|Done|Done'
)
Add-MsiTable Control 'Dialog_|Control|Type|X|Y|Width|Height|Attributes|Property|Text|Control_Next|Help' 's72|s50|s20|i2|i2|i2|i2|I4|S72|L0|S50|L50' 'Dialog_|Control' @(
    'FolderDlg|Heading|Text|16|12|346|25|3||{\Title}Axiom Lightning||',
    'FolderDlg|Subtitle|Text|17|39|344|23|3||Версия [ProductVersion] для Windows x64. Только для текущего пользователя.||',
    'FolderDlg|Label|Text|17|66|344|15|3||Папка установки||',
    'FolderDlg|Location|PathEdit|17|83|262|20|3|INSTALLDIR||Browse|Папка установки¦Папка установки',
    'FolderDlg|Browse|PushButton|285|82|76|22|3||Обзор...|Install|',
    'FolderDlg|Note|Text|17|111|344|34|3||{\Hint}Выберите отдельную папку для программы и плагинов. Профили, история и закладки останутся в папке данных пользователя.||',
    'FolderDlg|Separator|Line|0|154|378|1|3||||',
    'FolderDlg|Install|PushButton|180|166|96|23|3||Установить|Cancel|',
    'FolderDlg|Cancel|PushButton|283|166|78|23|3||Отмена|Location|',
    'BrowseDlg|Drives|DirectoryCombo|14|12|192|88|196611|BROWSEPATH||Up|Диск и папка¦Диск и папка',
    'BrowseDlg|Up|PushButton|212|11|58|20|3||Вверх|New|',
    'BrowseDlg|New|PushButton|276|11|88|20|3||Новая папка|Folders|',
    'BrowseDlg|Folders|DirectoryList|14|38|350|128|3|BROWSEPATH||Path|Папки¦Папки',
    'BrowseDlg|Label|Text|14|173|350|14|3||Полный путь||',
    'BrowseDlg|Path|PathEdit|14|187|350|20|3|BROWSEPATH||Choose|Полный путь¦Полный путь',
    'BrowseDlg|Choose|PushButton|176|224|100|22|3||Выбрать папку|Back|',
    'BrowseDlg|Back|PushButton|283|224|81|22|3||Отмена|Drives|',
    'FinishDlg|Heading|Text|17|14|344|26|3||{\Title}Lightning установлен||',
    'FinishDlg|Note|Text|17|46|344|25|3||Откройте браузер из меню «Пуск» или с рабочего стола.||',
    'FinishDlg|Done|PushButton|283|82|78|22|3||Готово|Done|'
)
Add-MsiTable ControlEvent 'Dialog_|Control_|Event|Argument|Condition|Ordering' 's72|s50|s50|l255|S255|I2' 'Dialog_|Control_|Event|Argument|Condition' @(
    'FolderDlg|Browse|[BROWSEPATH]|[INSTALLDIR]|1|1',
    'FolderDlg|Browse|SpawnDialog|BrowseDlg|1|2',
    'BrowseDlg|Up|DirectoryListUp|{}|1|1',
    'BrowseDlg|New|DirectoryListNew|{}|1|1',
    'BrowseDlg|Choose|[INSTALLDIR]|[BROWSEPATH]|1|1',
    'BrowseDlg|Choose|SetTargetPath|INSTALLDIR|1|2',
    'BrowseDlg|Choose|EndDialog|Return|1|3',
    'BrowseDlg|Back|EndDialog|Return|1|1',
    'FolderDlg|Install|SetTargetPath|INSTALLDIR|1|1',
    'FolderDlg|Install|EndDialog|Return|1|2',
    'FolderDlg|Cancel|EndDialog|Exit|1|1',
    'FinishDlg|Done|EndDialog|Return|1|1'
)
Add-MsiTable InstallUISequence $executeColumns $executeTypes 'Action' @(
    'FindRelatedProducts||25', 'AppSearch||50', 'LaunchConditions||100',
    'UsePriorFolder|NOT INSTALLDIR AND PRIORFOLDER|750',
    'CostInitialize||800', 'FileCost||900', 'CostFinalize||1000',
    'FolderDlg|NOT Installed AND NOT REMOVE AND UILevel = 5|1100',
    'ExecuteAction||1300', 'FinishDlg|NOT Installed AND NOT REMOVE AND UILevel = 5|-1'
)
