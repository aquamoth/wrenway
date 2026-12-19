var applyScheduleReboot = function () {
    Ext.getBody().mask('Loading', 'x-mask-loading');
    var applyCmds = ['schedule-reboot'];
    var activate = Ext.getCmp('scheduleRebootCheck').checked ? 'activate' : 'no activate';
    applyCmds.push(activate);
    var weekdays = Ext.getCmp('rebootWeekdays').items.map;
    if (Ext.getCmp('scheduleRebootCheck').checked) {
      var rebootTime = Ext.getCmp('startTime').value;
      var rebootDays = [];
      Object.keys(weekdays).map(function (key) {
        var wkDayCmp = weekdays[_S(key)];
        if (wkDayCmp.checked) {
          rebootDays.push(wkDayCmp.name);
        } else if (rec.data[_S(key)] === 'no') {
          // define cancel reboot days
          rebootDays.push(String.format('no {0}', wkDayCmp.name));
        }
      });
      applyCmds.push(String.format('reboot-time {0}', rebootTime));
      rebootDays.forEach(function (d) {
        applyCmds.push(d);
      });
    }
    applyCmds.push('exit');
    Ext.Ajax.request({
      url: zyCGI_P,
      method: 'POST',
      params: {
        filter: 'js2',
        cmd: composeCLI(applyCmds),
        //write: 0
      },
      callback: function (options, success, response) {
        Ext.getBody().unmask();
        putData2Store();
      }
    });
  };
