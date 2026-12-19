var download = function(what) {
        keepMe = true;
        var data = '/cgi-bin/export-cgi?category=config';
        var filename=what.get('_File_Name').replace(/[%]/, '%25').replace(/[&]/g, '%26').replace(/[#]/g, '%23').replace(/[+]/g, '%2B');
        data += '&arg0='+filename;
        location.href = data;
    }
    var doRun = function(what, opt) {
        var waitMsg = _T('_waitdata', '_Please_Wait');
        Ext.getBody().mask(waitMsg, 'x-mask-loading');
        timeCount(waitMsg);
        Ext.Ajax.request({
            url: zyCGI_P,
            method: 'POST',
            params: { filter:'js2', cmd:composeCLI(['apply /conf/' + what.get('_File_Name') + opt]) },
            callback: function(options, success, response){
                monitor(what.get('_File_Name'));
            }
        });
    }
    var monitor = function(name){
        Ext.Ajax.request({
            url: zyCGI_P,
            method: 'POST',
            params: { filter:'js2', cmd:composeCLI(['show apply status']), write:0 },
            timeout: 3000,
            callback: function(options, success, response){
                if(!success) {
                    monitor();
                } else {
                    var res = Ext.util.JSON.decode(js2json(response.responseText));
                    var _code = res.zyshdata0[0]._apply_status_code;
                    if (_code == 3) {
                        Ext.MessageBox.show({
                            msg: [_T('_button', '_Apply'), name, _T('_configfile', '_Successfully')].join(' '),
                            buttons: Ext.MessageBox.OK,
                            icon: Ext.MessageBox.INFO
                        });
                    } else if (_code == 4) {
                        Ext.MessageBox.show({
                            msg: [_T('_button', '_Apply'), name, _T('_configfile', '_Failed_Msg')].join(' '),
                            buttons: Ext.MessageBox.OK,
                            icon: Ext.MessageBox.ERROR
                        });
                    } else if (_code == 6) {
                        Ext.MessageBox.show({
                            msg: [_T('_button', '_Apply'), name, _T('_configfile', '_Failed_Rollback_Msg')].join(' '),
                            buttons: Ext.MessageBox.OK,
                            icon: Ext.MessageBox.INFO
                        });
                    }
                    runTask.stop(task);
                    Ext.getBody().unmask();
                }
            }
        });
    }
